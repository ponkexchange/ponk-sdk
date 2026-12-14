//! The Ponkfolio wallet's reads and the Payments agent.
//!
//! `ponk networks`, `ponk wallet <chain:address>...`, `ponk swap-quote` and
//! `ponk swap-status` read the public wallet data plane and never send the
//! API key. `ponk pay-agent`, `ponk payments`, `ponk payment` and `ponk pay`
//! use `PONK_API_KEY`. Nothing here signs: a quote is only read, and a
//! payment is made by the Payments agent inside the limits its owner signed.

use anyhow::{bail, Result};

use crate::table::{dash, render, usd, Align, DASH};
use crate::{client, print_json, Cli};

/// Base units as whole tokens, exactly: ("12500000", 6) is "12.5". The
/// string as sent when the decimals are unknown or it is not an integer.
pub fn units(amount: Option<&str>, decimals: Option<u8>) -> String {
    let Some(raw) = amount else { return DASH.to_string() };
    let (neg, digits) = match raw.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    let Some(d) = decimals.map(usize::from) else { return raw.to_string() };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return raw.to_string();
    }
    let digits = digits.trim_start_matches('0');
    let padded = format!("{digits:0>width$}", width = d + 1);
    let (whole, frac) = padded.split_at(padded.len() - d);
    let frac = frac.trim_end_matches('0');
    let sign = if neg && !(whole == "0" && frac.is_empty()) { "-" } else { "" };
    if frac.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{frac}")
    }
}

fn yes_no(v: Option<bool>) -> String {
    match v {
        Some(true) => "yes".into(),
        Some(false) => "no".into(),
        None => DASH.into(),
    }
}

pub async fn networks(cli: &Cli) -> Result<()> {
    let client = client(cli, false)?;
    if cli.json {
        return print_json(&client.get_dex_json("/dex/networks").await?);
    }
    let rows: Vec<Vec<String>> = client
        .wallet_networks()
        .await?
        .iter()
        .map(|n| {
            vec![
                dash(n.id.as_deref()),
                dash(n.name.as_deref()),
                dash(n.kind.as_deref()),
                n.evm_chain_id.map(|c| c.to_string()).unwrap_or_else(|| DASH.into()),
                dash(n.native_symbol.as_deref()),
                yes_no(n.portfolio),
                yes_no(n.same_chain_swap),
                yes_no(n.cross_chain),
                dash(n.router.as_deref()),
            ]
        })
        .collect();
    println!(
        "{}",
        render(
            &["NETWORK", "NAME", "KIND", "CHAIN ID", "COIN", "BALANCES", "SWAP", "BRIDGE", "ROUTER"],
            &[Align::Left, Align::Left, Align::Left, Align::Right, Align::Left, Align::Left, Align::Left, Align::Left, Align::Left],
            &rows,
        )
    );
    Ok(())
}

pub async fn portfolio(cli: &Cli, wallets: &[String]) -> Result<()> {
    let client = client(cli, false)?;
    if cli.json {
        let path = format!(
            "/dex/portfolio?wallets={}",
            crate::urlencode(&wallets.join(","))
        );
        return print_json(&client.get_dex_json(&path).await?);
    }
    let p = client.wallet_portfolio(wallets).await?;
    let rows: Vec<Vec<String>> = p
        .balances
        .iter()
        .map(|b| {
            let t = b.token.as_ref();
            let decimals = t.and_then(|t| t.decimals);
            let mut amount = units(b.amount.as_deref(), decimals);
            if b.unconfirmed_sats.is_some() {
                amount = format!("{amount} ({} pending)", units(b.unconfirmed_sats.as_deref(), decimals));
            }
            vec![
                dash(b.chain.as_deref()),
                dash(t.and_then(|t| t.symbol.as_deref())),
                amount,
                usd(b.usd_value),
                dash(b.wallet.as_deref()),
            ]
        })
        .collect();
    if rows.is_empty() {
        println!("No balances.");
    } else {
        println!(
            "{}",
            render(
                &["CHAIN", "TOKEN", "AMOUNT", "USD", "WALLET"],
                &[Align::Left, Align::Left, Align::Right, Align::Right, Align::Left],
                &rows,
            )
        );
    }
    println!();
    println!("total    {}", usd(p.total_usd));
    for c in &p.chains {
        if c.status.as_deref() != Some("ok") || c.unpriced_tokens_omitted.is_some() {
            let mut line = format!("{:<9}{}", dash(c.chain.as_deref()), dash(c.status.as_deref()));
            if let Some(r) = &c.reason {
                line.push_str(&format!(": {r}"));
            }
            if let Some(n) = c.unpriced_tokens_omitted {
                line.push_str(&format!(" ({n} unpriced tokens left out)"));
            }
            println!("{line}");
        }
    }
    Ok(())
}

pub async fn swap_quote(cli: &Cli, q: &ponk::SwapQuoteRequest) -> Result<()> {
    let client = client(cli, false)?;
    if cli.json {
        let mut path = format!(
            "/dex/quote?chain={}&tokenIn={}&tokenOut={}&amountIn={}",
            crate::urlencode(&q.chain),
            crate::urlencode(&q.token_in),
            crate::urlencode(&q.token_out),
            crate::urlencode(&q.amount_in)
        );
        for (k, v) in [
            ("slippageBps", q.slippage_bps.map(|v| v.to_string())),
            ("toChain", q.to_chain.clone()),
            ("wallet", q.wallet.clone()),
            ("toAddress", q.to_address.clone()),
        ] {
            if let Some(v) = v {
                path.push_str(&format!("&{k}={}", crate::urlencode(&v)));
            }
        }
        return print_json(&client.get_dex_json(&path).await?);
    }
    let quote = client.swap_quote(q).await?;
    let tin = quote.token_in.as_ref();
    let tout = quote.token_out.as_ref();
    let out_dec = tout.and_then(|t| t.decimals);
    let line = |k: &str, v: String| println!("{k:<14} {v}");
    line("quote", dash(quote.id.as_deref()));
    line("engine", quote.engine.clone().unwrap_or_else(|| "ponk".into()));
    line(
        "route",
        format!(
            "{} -> {}",
            dash(quote.chain.as_deref()),
            quote.to_chain.as_deref().or(quote.chain.as_deref()).unwrap_or(DASH)
        ),
    );
    line(
        "in",
        format!(
            "{} {}",
            units(quote.amount_in.as_deref(), tin.and_then(|t| t.decimals)),
            dash(tin.and_then(|t| t.symbol.as_deref()))
        ),
    );
    line("expires in", quote.ttl_ms.map(|ms| format!("{}s", ms / 1000)).unwrap_or_else(|| DASH.into()));
    println!();
    let rows: Vec<Vec<String>> = quote
        .routes
        .iter()
        .enumerate()
        .map(|(i, r)| {
            vec![
                if Some(i) == quote.best_index { format!("{i} best") } else { i.to_string() },
                dash(r.label.as_deref().or(r.venue.as_deref())),
                units(r.amount_out.as_deref(), out_dec),
                units(r.min_amount_out.as_deref(), out_dec),
                r.price_impact_bps.map(|b| format!("{b} bps")).unwrap_or_else(|| DASH.into()),
                usd(r.fee.as_ref().and_then(|f| f.network_fee_usd)),
                r.lifi
                    .as_ref()
                    .and_then(|l| l.execution_duration_sec)
                    .map(|s| format!("{s:.0}s"))
                    .unwrap_or_else(|| DASH.into()),
            ]
        })
        .collect();
    let out_symbol = dash(tout.and_then(|t| t.symbol.as_deref()));
    let out_head = format!("OUT {out_symbol}");
    let min_head = format!("MIN {out_symbol}");
    println!(
        "{}",
        render(
            &["#", "VIA", &out_head, &min_head, "IMPACT", "NETWORK USD", "TIME"],
            &[Align::Left, Align::Left, Align::Right, Align::Right, Align::Right, Align::Right, Align::Right],
            &rows,
        )
    );
    Ok(())
}

pub async fn swap_status(cli: &Cli, quote_id: &str, hash: &str) -> Result<()> {
    let client = client(cli, false)?;
    if cli.json {
        let path = format!(
            "/dex/swap/status?quoteId={}&hash={}",
            crate::urlencode(quote_id),
            crate::urlencode(hash)
        );
        return print_json(&client.get_dex_json(&path).await?);
    }
    let s = client.swap_status(quote_id, hash).await?;
    let line = |k: &str, v: String| println!("{k:<10} {v}");
    line("state", dash(s.state.as_deref()));
    if let Some(m) = &s.message {
        line("message", m.clone());
    }
    line("route", format!("{} -> {}", dash(s.from_chain.as_deref()), dash(s.to_chain.as_deref())));
    for (k, leg) in [("sent", s.sending.as_ref()), ("received", s.receiving.as_ref())] {
        if let Some(l) = leg {
            line(
                k,
                format!(
                    "{} {} {}",
                    dash(l.amount_decimal.as_deref()),
                    dash(l.symbol.as_deref()),
                    dash(l.tx_link.as_deref().or(l.tx_hash.as_deref()))
                ),
            );
        }
    }
    if let Some(link) = &s.explorer_link {
        line("explorer", link.clone());
    }
    Ok(())
}

pub async fn pay_agent(cli: &Cli) -> Result<()> {
    let client = client(cli, true)?;
    if cli.json {
        return print_json(&client.get_json("/v1/pay/agent").await?);
    }
    let Some(a) = client.payments_agent().await? else {
        println!("No Payments agent on this account. It is created in the Ponkfolio app.");
        return Ok(());
    };
    let line = |k: &str, v: String| println!("{k:<16} {v}");
    line("status", dash(a.status.as_deref()));
    let w = a.wallets.unwrap_or_default();
    line("solana wallet", dash(w.solana.as_deref()));
    line("base wallet", dash(w.base.as_deref()));
    let b = a.balances.unwrap_or_default();
    let sol = b.solana.unwrap_or_default();
    line("solana USDC", usd(sol.usdc));
    if let Some(base) = b.base {
        line("base USDC", usd(base.usdc));
    }
    if let Some(r) = &b.reason {
        line("balances", r.clone());
    }
    match &a.mandate {
        None => line("limits", "not set: every payment is refused until the owner signs limits in the app".into()),
        Some(m) => {
            line("per payment", usd(m.per_payment_cap_usd));
            line("monthly budget", usd(m.monthly_budget_usd));
            line("networks", if m.chains.is_empty() { DASH.into() } else { m.chains.join(", ") });
            line("payees", m.payees.len().to_string());
            line(
                "expires",
                format!("{}{}", dash(m.expires_at.as_deref()), if m.expired == Some(true) { " (expired)" } else { "" }),
            );
        }
    }
    line("spent, month", usd(a.spent_this_month_usd));
    line("budget left", usd(a.budget_left_usd));
    line("pending", a.pending_count.map(|n| n.to_string()).unwrap_or_else(|| DASH.into()));
    Ok(())
}

fn payment_rows(items: &[ponk::Payment]) -> Vec<Vec<String>> {
    items
        .iter()
        .map(|p| {
            vec![
                dash(p.id.as_deref()),
                dash(p.created_at.as_deref()),
                dash(p.status.as_deref()),
                usd(p.amount_usd),
                dash(p.chain.as_deref()),
                dash(p.label.as_deref().or(p.origin.as_deref()).or(p.payee.as_deref())),
                dash(p.reason.as_deref().or(p.approval_reason.as_deref())),
            ]
        })
        .collect()
}

const PAYMENT_HEADERS: [&str; 7] = ["ID", "CREATED", "STATUS", "USDC", "CHAIN", "PAYEE", "WHY"];
const PAYMENT_ALIGNS: [Align; 7] =
    [Align::Left, Align::Left, Align::Left, Align::Right, Align::Left, Align::Left, Align::Left];

pub async fn payments(cli: &Cli, status: Option<&str>, limit: u32) -> Result<()> {
    let client = client(cli, true)?;
    if cli.json {
        let mut path = format!("/v1/pay/requests?limit={limit}");
        if let Some(s) = status {
            path.push_str(&format!("&status={}", crate::urlencode(s)));
        }
        return print_json(&client.get_json(&path).await?);
    }
    let items = client.list_payments(status, Some(limit)).await?;
    if items.is_empty() {
        println!("No payments.");
        return Ok(());
    }
    println!("{}", render(&PAYMENT_HEADERS, &PAYMENT_ALIGNS, &payment_rows(&items)));
    Ok(())
}

pub async fn payment(cli: &Cli, id: &str) -> Result<()> {
    let client = client(cli, true)?;
    if cli.json {
        return print_json(&client.get_json(&format!("/v1/pay/requests/{}", crate::urlencode(id))).await?);
    }
    let p = client.get_payment(id).await?;
    let line = |k: &str, v: String| println!("{k:<12} {v}");
    line("id", dash(p.id.as_deref()));
    line("status", dash(p.status.as_deref()));
    line("amount", format!("{} USDC", usd(p.amount_usd)));
    line("chain", dash(p.chain.as_deref()));
    line("payee", dash(p.payee.as_deref()));
    if let Some(l) = &p.label {
        line("label", l.clone());
    }
    if let Some(u) = &p.resource_url {
        line("resource", u.clone());
    }
    if let Some(r) = p.reason.as_deref().or(p.approval_reason.as_deref()) {
        line("why", r.to_string());
    }
    line("transaction", dash(p.explorer_url.as_deref().or(p.signature.as_deref())));
    line("created", dash(p.created_at.as_deref()));
    if p.status.as_deref() == Some("pending_approval") {
        line("approve by", dash(p.expires_at.as_deref()));
        println!("Waiting for the owner, who approves or declines it in the Ponkfolio app.");
    }
    Ok(())
}

pub async fn pay(cli: &Cli, req: &ponk::PayRequest, confirm: bool) -> Result<()> {
    if !confirm {
        bail!(
            "a payment inside the owner's limits is sent at once, in real USDC, and cannot be reversed. \
             Run it again with --confirm. Nothing was paid."
        );
    }
    let client = client(cli, true)?;
    if cli.json {
        let body = serde_json::to_value(req.checked()?)?;
        return print_json(&client.post_json("/v1/pay", Some(&body), Some(client.fund_timeout())).await?);
    }
    let r = client.pay(req, true).await?;
    let id = dash(r.id.as_deref());
    match r.status.as_deref() {
        Some("paid") => {
            println!("PAID {} USDC on {} ({id})", usd(r.amount_usd), dash(r.chain.as_deref()));
            println!("transaction {}", dash(r.signature.as_deref()));
            if let Some(resp) = &r.response {
                println!("the resource answered HTTP {}:", resp.status.map(|s| s.to_string()).unwrap_or_else(|| DASH.into()));
                println!("{}", resp.body.as_deref().unwrap_or(""));
            }
        }
        Some("pending_approval") => {
            println!(
                "PENDING APPROVAL {} USDC ({id}), {}. Nothing was paid.",
                usd(r.amount_usd),
                dash(r.approval_reason.as_deref())
            );
            println!(
                "The owner approves or declines it in the Ponkfolio app. Read it with: ponk payment {id}. \
                 Do not send it again under a new idempotency key."
            );
        }
        Some("refused") => println!("REFUSED: {} Nothing was paid. ({id})", dash(r.reason.as_deref())),
        Some("unknown") => {
            println!("OUTCOME UNKNOWN ({id}): {}", dash(r.reason.as_deref()));
            println!("Do not pay again. Read it first: ponk payment {id}");
        }
        other => println!("{} ({id}): {}", other.unwrap_or(DASH).to_ascii_uppercase(), dash(r.reason.as_deref())),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::units;

    #[test]
    fn base_units_print_exactly() {
        assert_eq!(units(Some("12500000"), Some(6)), "12.5");
        assert_eq!(units(Some("150000"), Some(8)), "0.0015");
        assert_eq!(units(Some("-20000"), Some(8)), "-0.0002");
        assert_eq!(units(Some("0"), Some(18)), "0");
        assert_eq!(units(Some("1000000000"), Some(9)), "1");
        assert_eq!(units(Some("7"), None), "7");
        assert_eq!(units(Some("1.5"), Some(6)), "1.5");
        assert_eq!(units(None, Some(6)), "-");
    }
}
