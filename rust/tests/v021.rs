//! 0.18.0: Perpetuals on Hyperliquid. Bodies are written field for field
//! 0.21.0: $PONK holder tiers, funding a Perpetuals agent from Solana and
//! its Solana payouts, custom rules (switched off for accounts), the hedged
//! LP agent (switched off for accounts), the exit fee quote and the cards
//! after a close. Bodies follow `routes/ponk_perks.rs`,
//! `routes/perp_sol_funding.rs`, `routes/perp_sol_payout.rs`,
//! `routes/perp_agents.rs`, `routes/order_rules.rs`, `routes/hedges.rs`,
//! `routes/custody.rs` and `routes/positions.rs`; the request tests answer
//! from a one-request local server.

use ponk::perpetuals::PerpTrade;
use ponk::{
    Client, Error, ExitFeeQuote, HedgePreviewRequest, HedgeSettings, PerpLedger, PerpPreview,
    PonkPerks,
};

const AGENT: &str = "0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2b";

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

const PERKS: &str = r#"{"mint":"88btj3bmYgR28AqRkc7zPPr7ivb366jrXGkHKA5jpump","thresholdUi":1000000,"balanceUi":0.0,"holds":false,"shortfallUi":1000000.0,"discountPercent":10,"tier":"none","nextTier":{"tier":"1m","thresholdUi":1000000,"shortfallUi":1000000.0,"discountPercent":10},"tiers":[{"tier":"1m","thresholdUi":1000000,"discountPercent":10},{"tier":"5m","thresholdUi":5000000,"discountPercent":20}],"managedAgentFee":{"baseBps":800,"effectiveBps":800,"basePercent":8.0,"effectivePercent":8.0,"holderBps":720,"holderPercent":7.2,"tiers":[{"tier":"1m","bps":720,"percent":7.2},{"tier":"5m","bps":640,"percent":6.4}]},"exitFee":{"baseBps":100,"effectiveBps":100,"basePercent":1.0,"effectivePercent":1.0,"holderBps":90,"holderPercent":0.9,"tiers":[{"tier":"1m","bps":90,"percent":0.9},{"tier":"5m","bps":80,"percent":0.8}]}}"#;

#[test]
fn the_perks_read_carries_the_tier_and_each_rate_per_tier() {
    let p: PonkPerks = decode(PERKS);
    assert_eq!(p.tier.as_deref(), Some("none"));
    let next = p.next_tier.as_ref().unwrap();
    assert_eq!((next.tier.as_deref(), next.shortfall_ui), (Some("1m"), Some(1_000_000.0)));
    assert_eq!(p.tiers.len(), 2);
    assert_eq!((p.tiers[1].threshold_ui, p.tiers[1].discount_percent), (Some(5_000_000), Some(20)));
    assert_eq!(p.managed_agent_fee.as_ref().unwrap().rate_for("5m").unwrap().bps, Some(640));
    assert_eq!(p.exit_fee.as_ref().unwrap().rate_for("1m").unwrap().percent, Some(0.9));
    assert!(p.exit_fee.as_ref().unwrap().rate_for("10m").is_none());
    let old: PonkPerks = decode(r#"{"holds":false,"managedAgentFee":{"baseBps":800}}"#);
    assert!(old.tier.is_none() && old.tiers.is_empty() && old.managed_agent_fee.unwrap().tiers.is_empty());
}

#[tokio::test]
async fn the_exit_fee_quote_goes_with_the_session_never_the_key() {
    let (base, server) = one_shot(r#"{"applies":true,"fee_bps":80,"holds_ponk":true,"ponk_tier":"5m","deployed":true,"mandate_covers":true,"statement":"s"}"#);
    let c = Client::new(base, "ponk_live_k").unwrap();
    let q: ExitFeeQuote = c.exit_fee("sess_tok", AGENT).await.unwrap();
    assert_eq!((q.fee_bps, q.ponk_tier.as_deref()), (Some(80), Some("5m")));
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), format!("GET /agents/{AGENT}/exit-fee HTTP/1.1"));
    let lower = raw.to_ascii_lowercase();
    assert!(lower.contains("authorization: bearer sess_tok"), "{raw}");
    assert!(!lower.contains("ponk_live_k"), "{raw}");
}

#[tokio::test]
async fn an_empty_session_sends_nothing() {
    let c = Client::public("http://127.0.0.1:9").unwrap();
    assert!(matches!(c.perp_sol_payouts("", AGENT).await, Err(Error::InvalidArgument(_))));
    assert!(matches!(c.position_close_card(" ", "sig").await, Err(Error::InvalidArgument(_))));
}

#[tokio::test]
async fn solana_funding_prepare_and_submit() {
    let (base, server) = one_shot(r#"{"fundingId":"f1","transaction":"AQAB","asset":"SOL","amount":"2.5","amountUsd":"400","arrivesUsd":"398.2","atLeastUsd":"394.21","relayFeeUsd":"0.41","timeEstimateSecs":12,"route":"Relay","networkFeeSol":"0.000065","refundTo":"GYdJ","relayRequestId":"0xabc","slippageBps":100,"agentAccount":"0x1111111111111111111111111111111111111111","expiresAt":"2026-12-07T10:00:00Z","simulated":true}"#);
    let c = Client::public(base).unwrap();
    let q = c.perp_sol_fund_prepare("sess", AGENT, "SOL", "2.5").await.unwrap();
    assert_eq!((q.funding_id.as_deref(), q.at_least_usd.as_deref(), q.simulated), (Some("f1"), Some("394.21"), Some(true)));
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), format!("POST /perp-agents/{AGENT}/fund/solana/prepare HTTP/1.1"));
    assert_eq!(body_of(&raw), serde_json::json!({ "asset": "SOL", "amount": "2.5" }));

    let (base, server) = one_shot(r#"{"fundingId":"f1","status":"submitted","signature":"sig","sentence":"Sent."}"#);
    let c = Client::public(base).unwrap();
    let r = c.perp_sol_fund_submit("sess", AGENT, "f1", "BASE64").await.unwrap();
    assert_eq!(r.status.as_deref(), Some("submitted"));
    let raw = server.join().unwrap();
    assert_eq!(body_of(&raw), serde_json::json!({ "fundingId": "f1", "signedTransaction": "BASE64" }));
}

#[test]
fn deposits_payouts_and_the_ledger_payout() {
    let rows: Vec<ponk::PerpSolDeposit> = decode(r#"[{"id":"f","asset":"USDC","amount":"25","arrivesUsd":"24.9","atLeastUsd":"24.65","status":"relay_unknown","sentence":"s","signature":"sig","relayRequestId":"0xabc","destinationTx":null,"wallet":"GYdJ","outcomeUnknown":true,"links":{"relay":"https://relay.link/transaction/0xabc"},"createdAt":"t"}]"#);
    assert_eq!(rows[0].outcome_unknown, Some(true));
    let payout = r#"{"withdrawalId":"w1","wallet":"GYdJ","usdcAccount":"acct","amountUsd":"249","mintedUsd":"249","status":"delivered","outcomeUnknown":false,"burnTx":"0xburn","mintTx":"mint","sentence":"Delivered.","createdAt":"t"}"#;
    let p: Vec<ponk::PerpSolPayout> = decode(&format!("[{payout}]"));
    assert_eq!((p[0].status.as_deref(), p[0].mint_tx.as_deref()), (Some("delivered"), Some("mint")));
    let led: PerpLedger = decode(&format!(
        r#"{{"orders":[],"fills":[],"funding":[],"fees":[],"withdrawals":[{{"status":"confirmed","amountUsd":"249","exitFeeUsd":"2.5","destination":"0xdead","sentence":"s","at":"t","solanaPayout":{payout}}},{{"status":"confirmed","amountUsd":"10","exitFeeUsd":null,"destination":"0xbeef","sentence":"s","at":"t","solanaPayout":null}}]}}"#
    ));
    assert_eq!(led.withdrawals[0].solana_payout.as_ref().unwrap().usdc_account.as_deref(), Some("acct"));
    assert!(led.withdrawals[1].solana_payout.is_none());
}

fn rules() -> serde_json::Value {
    serde_json::json!({
        "rules": [{ "if": { "all": [{ "metric": "position", "op": "eq", "value": "flat" }] },
                    "then": { "action": "open", "side": "long", "size_usd": 200 } }],
        "guards": { "cooldown_secs": 900, "max_actions_per_day": 12 }
    })
}

#[test]
fn both_sides_only_with_rules() {
    assert!(PerpTrade::new("BTC", "both", 3, "500", "3").check().is_err());
    let t = PerpTrade::new("BTC", "both", 3, "500", "3").rules(rules());
    t.check().unwrap();
    let body = serde_json::to_value(&t).unwrap();
    assert_eq!(body["rules"], rules());
    assert!(serde_json::to_value(PerpTrade::new("BTC", "long", 3, "500", "3")).unwrap().get("rules").is_none());
    let p: PerpPreview = decode(r#"{"ok":true,"rules":{"rules":[]},"ruleWarnings":["w"]}"#);
    assert_eq!(p.rule_warnings, vec!["w".to_string()]);
}

#[tokio::test]
async fn rules_set_and_validate() {
    let (base, server) = one_shot(r#"{"ok":true,"rules":null,"warnings":[]}"#);
    let c = Client::new(base, "k").unwrap();
    c.set_perp_agent_rules(AGENT, None).await.unwrap();
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), format!("PUT /v1/perp-agents/{AGENT}/rules HTTP/1.1"));
    assert_eq!(body_of(&raw), serde_json::json!({ "rules": null }));

    let (base, server) = one_shot(r#"{"ok":true,"config":{},"warnings":["w"]}"#);
    let c = Client::new(base, "k").unwrap();
    let r = c.validate_custom_rules("perps", &rules(), Some("both"), Some(1000.0)).await.unwrap();
    assert_eq!(r.warnings, vec!["w".to_string()]);
    let raw = server.join().unwrap();
    assert_eq!(body_of(&raw)["maxPositionUsd"], 1000.0);
    assert!(matches!(c.validate_custom_rules("lp", &rules(), None, None).await, Err(Error::InvalidArgument(_))));
}

#[tokio::test]
async fn order_rule_update_sends_only_what_is_set() {
    let (base, server) = one_shot(r#"{"id":"r1","status":"paused","links":[{"id":"l1","sign_url":"https://ponk.exchange/orders/sign?r=l1"}]}"#);
    let c = Client::new(base, "k").unwrap();
    let r = c.update_order_rule("r1", None, None, Some("paused")).await.unwrap();
    assert_eq!(r.links[0].sign_url.as_deref(), Some("https://ponk.exchange/orders/sign?r=l1"));
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), "PUT /v1/order-rules/r1 HTTP/1.1");
    assert_eq!(body_of(&raw), serde_json::json!({ "status": "paused" }));
    assert!(matches!(c.update_order_rule("r1", None, None, Some("done")).await, Err(Error::InvalidArgument(_))));
}

#[tokio::test]
async fn the_hedge_preview_and_set() {
    let (base, server) = one_shot(r#"{"eligible":true,"coin":"SOL","token":"SOL","markPx":150.0,"fundingHourly":0.0000125,"fundingForShort":"income","basis":"deposit","hedgeSize":"3.33","hedgeUsd":499.5,"marginNeededUsd":166.5,"capitalUsd":249.75,"belowMinimum":false,"why":null}"#);
    let c = Client::new(base, "k").unwrap();
    let req = HedgePreviewRequest { dex: Some("meteora_dlmm".into()), pool_address: Some("POOL".into()), capital_usd: Some(1000.0), ..Default::default() };
    let p = c.hedge_preview(&req).await.unwrap();
    assert_eq!((p.hedge_size.as_deref(), p.funding_for_short.as_deref()), (Some("3.33"), Some("income")));
    let raw = server.join().unwrap();
    assert_eq!(body_of(&raw), serde_json::json!({ "dex": "meteora_dlmm", "poolAddress": "POOL", "capitalUsd": 1000.0 }));

    let (base, server) = one_shot(r#"{"hedge":{"lpAgentId":"a","perpAgentId":"p","coin":"SOL","coinUnit":1,"ratio":"1","leverage":3,"bandPct":"10","minChangeUsd":"25","cooldownSecs":900,"practice":true,"enabled":true},"created":true,"capitalUsd":250.0,"next":"n"}"#);
    let c = Client::new(base, "k").unwrap();
    let s = c.set_hedge(AGENT, &HedgeSettings { enabled: Some(true), band_pct: Some(10.0), ..Default::default() }).await.unwrap();
    assert_eq!((s.created, s.hedge.unwrap().band_pct.as_deref()), (Some(true), Some("10")));
    let raw = server.join().unwrap();
    assert_eq!(request_line(&raw), format!("PUT /v1/agents/{AGENT}/hedge HTTP/1.1"));
    assert_eq!(body_of(&raw), serde_json::json!({ "enabled": true, "bandPct": 10.0 }));
}

#[test]
fn the_close_card() {
    let c: ponk::PositionCloseCard = decode(r#"{"signature":"sig","dex":"orca","position_address":"POS","pool_address":"POOL","pnl_usd":12.5,"pnl_pct":2.5,"capital_usd":500.0,"value_usd":512.5,"fees_usd":null,"il_usd":null,"closed_at":"2026-12-07T06:00:00Z"}"#);
    assert_eq!((c.pnl_usd, c.fees_usd), (Some(12.5), None));
}
