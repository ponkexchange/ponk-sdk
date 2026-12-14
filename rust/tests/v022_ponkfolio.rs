//! 0.22.0: the Ponkfolio wallet data plane and the Payments agent.
//!
//! The bodies are the files in `tests/fixtures/ponkfolio`, written field for
//! field from the server code that builds them: ponk-dex `routes/networks.rs`
//! (`table`), `routes/portfolio.rs` with `ponk_core_types::PortfolioReport`
//! (camelCase), `lifi.rs` (`map_quote`, `map_status`), `routes/lifi_swap.rs`
//! (`prepare`, `prepare_evm`, `status`), `ponk_core_types::Quote` and
//! `PreparedSwap`, and apps/api `routes/pay.rs` (`PayResult`,
//! `PayAgentView`, `PayRequestView`). The request tests answer from a
//! one-request local server.

use ponk::{
    Client, Error, PayRequest, PayResult, PrepareSwapRequest, PreparedSwap, SwapQuote,
    SwapQuoteRequest, SwapStatus, WalletNetwork, WalletPortfolio,
};

const QID: &str = "5f0c2b1e-8a3d-4c6e-9b7f-1a2b3c4d5e6f";
const SOL: &str = "GYdJRSHcQxmPDVxEoXgJh8FoM6qKyFv6YjZcDqsXWvbK";
const EVM: &str = "0x1111111111111111111111111111111111111111";

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("fixtures/ponkfolio/", $name))
    };
}

/// The `data` of a `{"data": ...}` fixture, decoded.
fn data<T: serde::de::DeserializeOwned>(body: &str) -> T {
    let v: serde_json::Value = serde_json::from_str(body).unwrap();
    serde_json::from_value(v["data"].clone()).unwrap()
}

fn decode<T: serde::de::DeserializeOwned>(body: &str) -> T {
    serde_json::from_str(body).unwrap()
}

fn one_shot(body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    one_shot_status("200 OK", body.to_string())
}

fn one_shot_status(status: &'static str, body: String) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = sock.read(&mut chunk).unwrap();
            buf.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&buf).to_string();
            if let Some(h) = text.find("\r\n\r\n") {
                let len = text[..h]
                    .lines()
                    .find_map(|l| {
                        let l = l.to_ascii_lowercase();
                        l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if buf.len() >= h + 4 + len {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        write!(
            sock,
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        String::from_utf8(buf).unwrap()
    });
    (format!("http://{addr}"), handle)
}

fn request_line(raw: &str) -> &str {
    raw.lines().next().unwrap_or("")
}

fn body_of(raw: &str) -> serde_json::Value {
    let at = raw.find("\r\n\r\n").expect("a request has a header block");
    serde_json::from_str(&raw[at + 4..]).unwrap()
}

fn no_credential(raw: &str) {
    let lower = raw.to_ascii_lowercase();
    assert!(!lower.contains("authorization:"), "{raw}");
    assert!(!lower.contains("ponk_live_k"), "{raw}");
}

#[test]
fn networks_decode() {
    let nets: Vec<WalletNetwork> = data(fixture!("networks.json"));
    let ids: Vec<_> = nets.iter().map(|n| n.id.as_deref().unwrap()).collect();
    assert_eq!(ids, ["solana", "bitcoin", "base", "bsc", "arc"]);
    let by = |id: &str| nets.iter().find(|n| n.id.as_deref() == Some(id)).unwrap();
    assert_eq!((by("base").evm_chain_id, by("base").router.as_deref()), (Some(8453), Some("ponk")));
    assert_eq!(by("bsc").aliases, ["bnb", "56"]);
    assert!(by("bitcoin").router.is_none());
    assert_eq!((by("bitcoin").same_chain_swap, by("bitcoin").native_decimals), (Some(false), Some(8)));
    assert!(by("solana").evm_chain_id.is_none());
    assert_eq!(by("arc").quote_gas_coin_as.as_deref(), Some("0x3600000000000000000000000000000000000000"));
}

#[test]
fn portfolio_decodes_a_null_total_an_unsupported_chain_and_a_bitcoin_row() {
    let p: WalletPortfolio = data(fixture!("portfolio.json"));
    assert!(p.total_usd.is_none());
    assert!(p.claimable_fees_usd.is_none());
    assert_eq!(p.by_chain.get("bsc"), Some(&150.25));
    assert_eq!(p.by_protocol.get("wallet"), Some(&285.25));
    let usdc = &p.balances[0];
    assert!(usdc.usd_value.is_none(), "an unpriced holding is None, never 0");
    assert_eq!(usdc.amount.as_deref(), Some("12500000"));
    assert_eq!(usdc.token.as_ref().unwrap().decimals, Some(6));
    let btc = &p.balances[2];
    assert_eq!((btc.chain.as_deref(), btc.amount.as_deref(), btc.unconfirmed_sats.as_deref()), (Some("bitcoin"), Some("150000"), Some("-20000")));
    assert_eq!(p.chain_status("tron").unwrap().status.as_deref(), Some("unsupported"));
    let bsc = p.chain_status("bsc").unwrap();
    assert_eq!((bsc.status.as_deref(), bsc.unpriced_tokens_omitted), (Some("native_only"), Some(3)));
    assert!(p.chain_status("ethereum").is_none());
}

#[test]
fn a_lifi_cross_chain_quote_decodes() {
    let q: SwapQuote = data(fixture!("quote_lifi.json"));
    assert_eq!((q.id.as_deref(), q.engine.as_deref(), q.to_chain.as_deref(), q.cross_chain), (Some(QID), Some("lifi"), Some("base"), Some(true)));
    assert_eq!((q.ttl_ms, q.wallet_bound), (Some(60_000), Some(true)));
    let r = q.best().unwrap();
    assert_eq!((r.amount_out.as_deref(), r.min_amount_out.as_deref()), (Some("99412000"), Some("98914940")));
    assert!(r.price_impact_bps.is_none());
    assert!(r.platform_fee.is_none());
    let l = r.lifi.as_ref().unwrap();
    assert_eq!((l.bridge.as_deref(), l.execution_duration_sec, l.ponk_fee_bps), (Some("Mayan"), Some(45.0), Some(20)));
    assert_eq!(l.fees.iter().map(|f| f.included).collect::<Vec<_>>(), [Some(true), Some(false)]);
    assert_eq!(r.fee.as_ref().unwrap().gas_units.as_deref(), Some("~250000"));

    let p: SwapQuote = data(fixture!("quote_ponk.json"));
    assert!(p.engine.is_none() && p.to_chain.is_none());
    assert_eq!(p.best().unwrap().platform_fee.as_ref().unwrap().bps, Some(20));
    assert_eq!(p.best().unwrap().raw.as_ref().unwrap()["inAmount"], "1000000000");
    assert!(p.routes[1].fee.as_ref().unwrap().network_fee_usd.is_none());
    let none: SwapQuote = decode(r#"{"routes":[],"bestIndex":0}"#);
    assert!(none.best().is_none());
}

#[test]
fn every_prepare_kind_decodes() {
    let s: PreparedSwap = data(fixture!("prepare_solana.json"));
    assert_eq!((s.kind.as_deref(), s.transaction_base64.as_deref(), s.last_valid_block_height), (Some("solana"), Some("AQABAgME"), Some(312_000_123)));
    assert!(s.simulation.is_none() && s.lifi.is_none() && s.steps.is_empty());

    let e: PreparedSwap = data(fixture!("prepare_evm_lifi.json"));
    assert_eq!(e.kind.as_deref(), Some("evm"));
    assert_eq!(e.steps.iter().map(|x| x.step_type.as_deref().unwrap()).collect::<Vec<_>>(), ["approval", "swap"]);
    assert_eq!((e.steps[0].gas_limit.as_deref(), e.steps[0].chain_id_num), (Some("66000"), Some(8453)));
    assert!(e.steps[1].gas_limit.is_none());
    assert_eq!(e.simulation.as_ref().unwrap().status.as_deref(), Some("skipped"));
    let t = e.lifi.as_ref().unwrap();
    assert_eq!((t.quote_id.as_deref(), t.min_amount_out.as_deref()), (Some(QID), Some("98914940")));

    let sl: PreparedSwap = data(fixture!("prepare_solana_lifi.json"));
    assert_eq!((sl.kind.as_deref(), sl.simulation.as_ref().unwrap().status.as_deref()), (Some("solana"), Some("ok")));
    assert!(sl.last_valid_block_height.is_none());

    let b: PreparedSwap = data(fixture!("prepare_bitcoin.json"));
    assert_eq!((b.kind.as_deref(), b.psbt_hex.as_deref(), b.value_sats.as_deref()), (Some("bitcoin"), Some("70736274ff01"), Some("150000")));
    assert!(b.to.as_deref().unwrap().starts_with("bc1q"));
}

#[test]
fn status_decodes() {
    let s: SwapStatus = data(fixture!("status_done.json"));
    assert_eq!((s.state.as_deref(), s.lifi_status.as_deref(), s.substatus.as_deref()), (Some("done"), Some("DONE"), Some("COMPLETED")));
    assert!(s.is_final());
    assert_eq!(s.receiving.as_ref().unwrap().amount_decimal.as_deref(), Some("99.412"));
    let p: SwapStatus = data(fixture!("status_pending.json"));
    assert_eq!((p.state.as_deref(), p.message.as_deref()), (Some("pending"), Some("Not seen by LI.FI yet")));
    assert!(!p.is_final());
    assert!(p.receiving.as_ref().unwrap().chain.is_none());
}

#[test]
fn pay_answers_decode() {
    let paid: PayResult = decode(fixture!("pay_paid.json"));
    assert!(paid.is_paid());
    let resp = paid.response.unwrap();
    assert_eq!((resp.status, resp.content_type.as_deref()), (Some(200), Some("application/json")));
    let pending: PayResult = decode(fixture!("pay_pending.json"));
    assert!(pending.needs_approval());
    assert_eq!((pending.approval_reason.as_deref(), pending.amount_usd), (Some("over_cap"), Some(250.0)));
    assert!(pending.signature.is_none() && pending.response.is_none());
    let refused: PayResult = decode(fixture!("pay_refused.json"));
    assert_eq!((refused.status.as_deref(), refused.reason.as_deref()), (Some("refused"), Some("The Payments agent is paused.")));
    assert!(!refused.is_paid() && !refused.needs_approval() && !refused.is_unknown());
}

#[tokio::test]
async fn networks_go_to_dex_without_the_key() {
    let (base, server) = one_shot(fixture!("networks.json"));
    let c = Client::new(base, "ponk_live_k").unwrap();
    assert_eq!(c.wallet_networks().await.unwrap().len(), 5);
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), "GET /dex/networks HTTP/1.1");
    no_credential(&raw);
}

#[tokio::test]
async fn the_portfolio_query_carries_every_entry_and_no_key() {
    let (base, server) = one_shot(fixture!("portfolio.json"));
    let c = Client::new(base, "ponk_live_k").unwrap();
    let p = c.wallet_portfolio(&[format!("solana:{SOL}"), format!("bsc:{EVM}")]).await.unwrap();
    assert!(p.total_usd.is_none());
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), format!("GET /dex/portfolio?wallets=solana%3A{SOL}%2Cbsc%3A{EVM} HTTP/1.1"));
    no_credential(&raw);
}

#[tokio::test]
async fn a_bad_wallet_list_sends_nothing() {
    let c = Client::public("http://127.0.0.1:9").unwrap();
    let empty: [&str; 0] = [];
    assert!(matches!(c.wallet_portfolio(&empty).await, Err(Error::InvalidArgument(_))));
    assert!(matches!(c.wallet_portfolio(&["solana"]).await, Err(Error::InvalidArgument(_))));
    assert!(matches!(c.wallet_portfolio(&["solana:"]).await, Err(Error::InvalidArgument(_))));
    assert!(matches!(c.wallet_portfolio(&["solana:a,bsc:b"]).await, Err(Error::InvalidArgument(_))));
    let many = vec![format!("solana:{SOL}"); 41];
    assert!(matches!(c.wallet_portfolio(&many).await, Err(Error::InvalidArgument(_))));
}

#[tokio::test]
async fn the_quote_query_and_no_key() {
    let (base, server) = one_shot(fixture!("quote_lifi.json"));
    let c = Client::new(base, "ponk_live_k").unwrap();
    let q = SwapQuoteRequest {
        slippage_bps: Some(50),
        to_chain: Some("base".into()),
        wallet: Some(SOL.into()),
        to_address: Some(EVM.into()),
        ..SwapQuoteRequest::new("solana", "EPjF", "0x8335", "100000000")
    };
    assert_eq!(c.swap_quote(&q).await.unwrap().engine.as_deref(), Some("lifi"));
    let raw = server.join().unwrap();
    assert_eq!(
        request_line(&raw),
        format!("GET /dex/quote?chain=solana&tokenIn=EPjF&tokenOut=0x8335&amountIn=100000000&slippageBps=50&toChain=base&wallet={SOL}&toAddress={EVM} HTTP/1.1")
    );
    no_credential(&raw);
}

#[tokio::test]
async fn an_amount_that_is_not_base_units_sends_nothing() {
    let c = Client::public("http://127.0.0.1:9").unwrap();
    for bad in ["1.5", "-1", "", "1e9"] {
        let q = SwapQuoteRequest::new("solana", "a", "b", bad);
        assert!(matches!(c.swap_quote(&q).await, Err(Error::InvalidArgument(_))), "{bad}");
    }
}

#[tokio::test]
async fn the_prepare_body_and_no_key() {
    let (base, server) = one_shot(fixture!("prepare_evm_lifi.json"));
    let c = Client::new(base, "ponk_live_k").unwrap();
    let req = PrepareSwapRequest {
        route_index: Some(0),
        priority: Some("high".into()),
        to_address: Some(SOL.into()),
        ..PrepareSwapRequest::new(QID, EVM)
    };
    let p = c.prepare_swap(&req).await.unwrap();
    assert_eq!(p.steps.len(), 2);
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), "POST /dex/swap/prepare HTTP/1.1");
    assert_eq!(
        body_of(&raw),
        serde_json::json!({ "quoteId": QID, "wallet": EVM, "routeIndex": 0, "priority": "high", "toAddress": SOL })
    );
    no_credential(&raw);
    let c = Client::public("http://127.0.0.1:9").unwrap();
    let bad = PrepareSwapRequest { priority: Some("turbo".into()), ..PrepareSwapRequest::new(QID, EVM) };
    assert!(matches!(c.prepare_swap(&bad).await, Err(Error::InvalidArgument(_))));
    assert!(matches!(c.prepare_swap(&PrepareSwapRequest::new("", EVM)).await, Err(Error::InvalidArgument(_))));
}

#[tokio::test]
async fn a_risk_refusal_keeps_its_details() {
    let body = r#"{"error":{"code":"risk_rejected","message":"Add SOL for network fees","details":{"checks":[],"simulation":{"status":"failed","detail":"Add SOL for network fees","logs":[],"reason":"no_sol_for_fees"}}}}"#;
    let (base, server) = one_shot_status("422 Unprocessable Entity", body.to_string());
    let c = Client::public(base).unwrap();
    let err = c.prepare_swap(&PrepareSwapRequest::new(QID, SOL)).await.unwrap_err();
    let api = err.api().unwrap();
    assert_eq!((api.status, api.code.as_str()), (422, "risk_rejected"));
    assert_eq!(api.details().unwrap()["simulation"]["reason"], "no_sol_for_fees");
    server.join().unwrap();
}

#[tokio::test]
async fn an_expired_quote_is_410_without_details() {
    let (base, server) = one_shot_status(
        "410 Gone",
        r#"{"error":{"code":"quote_expired","message":"quote has expired; fetch a new quote"}}"#.to_string(),
    );
    let c = Client::public(base).unwrap();
    let err = c.prepare_swap(&PrepareSwapRequest::new(QID, SOL)).await.unwrap_err();
    let api = err.api().unwrap();
    assert_eq!((api.status, api.code.as_str()), (410, "quote_expired"));
    assert!(api.details().is_none());
    server.join().unwrap();
}

#[tokio::test]
async fn the_status_query_and_no_key() {
    let (base, server) = one_shot(fixture!("status_done.json"));
    let c = Client::new(base, "ponk_live_k").unwrap();
    let hash = format!("0x{}", "ab".repeat(32));
    assert!(c.swap_status(QID, &hash).await.unwrap().is_final());
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), format!("GET /dex/swap/status?quoteId={QID}&hash={hash} HTTP/1.1"));
    no_credential(&raw);
    let c = Client::public("http://127.0.0.1:9").unwrap();
    assert!(matches!(c.swap_status(QID, " ").await, Err(Error::InvalidArgument(_))));
}

#[tokio::test]
async fn the_payments_agent_is_read_with_the_key() {
    let (base, server) = one_shot(fixture!("pay_agent.json"));
    let c = Client::new(base, "ponk_live_k").unwrap();
    let a = c.payments_agent().await.unwrap().unwrap();
    assert_eq!((a.status.as_deref(), a.pending_count, a.budget_left_usd), (Some("active"), Some(1), Some(187.7)));
    let m = a.mandate.unwrap();
    assert_eq!((m.per_payment_cap_usd, m.monthly_budget_usd, m.expired), (Some(25.0), Some(200.0), Some(false)));
    assert_eq!(m.payees.len(), 2);
    assert!(m.withdrawal.unwrap().base.is_none());
    let b = a.balances.unwrap();
    assert_eq!(b.solana.unwrap().usdc, Some(42.5));
    assert!(b.base.unwrap().eth.is_none());
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), "GET /v1/pay/agent HTTP/1.1");
    assert!(raw.to_ascii_lowercase().contains("authorization: bearer ponk_live_k"));
}

#[tokio::test]
async fn no_payments_agent_is_none() {
    let (base, server) = one_shot(r#"{"agent":null}"#);
    let c = Client::new(base, "k").unwrap();
    assert!(c.payments_agent().await.unwrap().is_none());
    server.join().unwrap();
}

#[tokio::test]
async fn pay_without_confirm_sends_nothing() {
    // Port 9 is never answered: a request would fail with a transport error,
    // so InvalidArgument proves nothing was sent.
    let c = Client::new("http://127.0.0.1:9", "k").unwrap();
    let r = c.pay(&PayRequest::to_address(SOL, 1.0), false).await;
    assert!(matches!(r, Err(Error::InvalidArgument(ref m)) if m.contains("Nothing was sent")));
}

#[tokio::test]
async fn a_malformed_payment_sends_nothing() {
    let c = Client::new("http://127.0.0.1:9", "k").unwrap();
    let bad = [
        PayRequest::x402("http://api.example.com/x"),
        PayRequest { to: Some(SOL.into()), ..PayRequest::x402("https://api.example.com/x") },
        PayRequest { method: Some("PUT".into()), ..PayRequest::x402("https://api.example.com/x") },
        PayRequest { to: Some(SOL.into()), ..PayRequest::default() },
        PayRequest::to_address(SOL, 0.0),
        PayRequest::to_address(SOL, f64::NAN),
        PayRequest::to_address("not-an-address", 1.0),
        PayRequest { chain: Some("base".into()), ..PayRequest::to_address(SOL, 1.0) },
        PayRequest { chain: Some("solana".into()), ..PayRequest::to_address(EVM, 1.0) },
        PayRequest { method: Some("POST".into()), ..PayRequest::to_address(SOL, 1.0) },
        PayRequest { idempotency_key: Some(String::new()), ..PayRequest::to_address(SOL, 1.0) },
        PayRequest { idempotency_key: Some("k".repeat(129)), ..PayRequest::to_address(SOL, 1.0) },
    ];
    for req in &bad {
        assert!(matches!(c.pay(req, true).await, Err(Error::InvalidArgument(_))), "{req:?}");
    }
}

#[tokio::test]
async fn an_address_payment_infers_the_chain() {
    let (base, server) = one_shot(fixture!("pay_pending.json"));
    let c = Client::new(base, "ponk_live_k").unwrap();
    let req = PayRequest {
        label: Some("Vercel".into()),
        idempotency_key: Some("inv-42".into()),
        ..PayRequest::to_address(SOL, 250.0)
    };
    assert!(c.pay(&req, true).await.unwrap().needs_approval());
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), "POST /v1/pay HTTP/1.1");
    assert_eq!(
        body_of(&raw),
        serde_json::json!({ "to": SOL, "chain": "solana", "amountUsd": 250.0, "label": "Vercel", "idempotencyKey": "inv-42" })
    );
    assert!(raw.to_ascii_lowercase().contains("authorization: bearer ponk_live_k"));
    assert_eq!(PayRequest::to_address(EVM, 1.5).checked().unwrap().chain.as_deref(), Some("base"));
}

#[tokio::test]
async fn an_x402_payment_sends_the_url() {
    let (base, server) = one_shot(fixture!("pay_paid.json"));
    let c = Client::new(base, "k").unwrap();
    let req = PayRequest {
        method: Some("post".into()),
        body: Some(r#"{"q":1}"#.into()),
        ..PayRequest::x402("https://api.example.com/weather")
    };
    assert!(c.pay(&req, true).await.unwrap().is_paid());
    let raw = server.join().unwrap();
    assert_eq!(
        body_of(&raw),
        serde_json::json!({ "url": "https://api.example.com/weather", "method": "POST", "body": "{\"q\":1}" })
    );
}

#[tokio::test]
async fn list_payments_reads_items() {
    let (base, server) = one_shot(fixture!("payments.json"));
    let c = Client::new(base, "k").unwrap();
    let rows = c.list_payments(Some("pending_approval"), Some(10)).await.unwrap();
    assert_eq!(rows.iter().map(|r| r.status.as_deref().unwrap()).collect::<Vec<_>>(), ["pending_approval", "paid"]);
    assert_eq!((rows[0].cap_usd, rows[0].fee_usd), (Some(25.0), Some(1.25)));
    assert_eq!(rows[0].network_fee.as_ref().unwrap().symbol.as_deref(), Some("SOL"));
    assert!(rows[0].approval_message.as_deref().unwrap().starts_with("Approve payment"));
    assert!(rows[1].approval_message.is_none());
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), "GET /v1/pay/requests?status=pending_approval&limit=10 HTTP/1.1");
}

#[tokio::test]
async fn get_payment_encodes_the_id() {
    let (base, server) = one_shot(fixture!("payment.json"));
    let c = Client::new(base, "k").unwrap();
    let p = c.get_payment("a/b").await.unwrap();
    assert_eq!((p.status.as_deref(), p.source.as_deref()), (Some("paid"), Some("x402")));
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), "GET /v1/pay/requests/a%2Fb HTTP/1.1");
}

#[cfg(feature = "webhooks")]
#[test]
fn the_payment_webhook_kinds_are_listed() {
    for k in ["payment_approval", "payment_paid", "payment_refused"] {
        assert!(ponk::webhooks::EVENT_KINDS.contains(&k), "{k}");
    }
}
