# ponk (Rust)

A thin client for the ponk public API: create and drive liquidity agents on
Solana, Ethereum, Arbitrum, Base, BNB Chain, Robinhood Chain and Elysium, read their
live positions, PnL and fees, and move funds home.

One method per endpoint, typed results, four dependencies (plus two for webhook
verification, behind a default feature), no code generation. It never computes
a number the server did not send.

## Add it

The crate is on crates.io as `ponk`. Or depend on it from git, or by path from
a local clone:

```toml
[dependencies]
ponk = "0.17"
# or: ponk = { git = "https://github.com/ponkexchange/ponk-sdk" }
# or, from a local clone:
# ponk = { path = "../ponk-sdk/rust" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

It is its own workspace, so it builds on its own and pulls nothing from the
ponk server workspace. TLS is a feature: `rustls-tls` by default, or

```toml
ponk = { git = "https://github.com/ponkexchange/ponk-sdk", default-features = false, features = ["native-tls", "webhooks"] }
```

to use the platform's own TLS instead. Leave `webhooks` out of that list if
you never receive webhooks, and `hmac` and `sha2` drop out of the build.

## Get a key

Open [Settings, API keys](https://ponk.exchange/settings) in the app with your
wallet. Name the key, pick **Read only** (`read`) or **Read and act**
(`trade`), and copy the secret. It is shown once: the server stores only a hash
of it, so it genuinely cannot be shown again. Lost keys get revoked and
replaced, not recovered.

A key carries exactly the authority of the wallet that minted it. It can never
see or touch another account, and it cannot mint or revoke keys, so a leaked
key cannot extend or outlive its own revocation.

## Quickstart

```rust
use ponk::{Client, Error, DEFAULT_BASE_URL};

#[tokio::main]
async fn main() -> Result<(), Error> {
    let ponk = Client::new(DEFAULT_BASE_URL, std::env::var("PONK_API_KEY").unwrap())?;

    let me = ponk.whoami().await?;
    println!("acting as {:?} with scope {:?}", me.wallet_address, me.scope);

    for agent in ponk.list_agents().await? {
        let id = agent.id.clone().unwrap_or_default();
        let perf = ponk.agent_performance(&id).await?;

        // Every USD field is a string or None. None means "could not be
        // priced", never zero, so print a dash rather than a number you do
        // not have.
        println!(
            "{:?}  value {}  pnl {}",
            agent.name,
            perf.current_value_usd.as_deref().unwrap_or("-"),
            perf.pnl_usd.as_deref().unwrap_or("-"),
        );
    }
    Ok(())
}
```

The same thing runs as an example:

```bash
PONK_API_KEY=ponk_live_... cargo run --example quickstart
```

Create an agent, watch it think, then let it trade:

```rust
use ponk::NewAgent;

let agent = ponk
    .create_agent(
        &NewAgent::new(
            "sol-usdc runner",
            me.wallet_address.clone().unwrap(),  // must be the key's own wallet
            "meteora_dlmm",                      // meteora_dlmm | meteora_damm_v2 | orca | raydium
            "bin_rebalancer",
            serde_json::json!({
                "kind": "bin_rebalancer",
                "bin_range_width": 20,
                "rebalance_threshold_bins": 5
            }),
        )
        .pool_address("POOL_ADDRESS")
        .dry_run(true),                          // left unset, /v1 creates a LIVE agent
    )
    .await?;

// A dry-run agent runs its whole strategy loop and logs every decision to
// list_logs without sending a transaction. Read those logs before going live.
ponk.set_dry_run(agent.id.as_deref().unwrap(), false).await?;
```

Move funds home:

```rust
let wallet = ponk.agent_wallet(&id).await?;
println!("{:?} holds {:?} lamports", wallet.pubkey, wallet.lamports);

ponk.withdraw(&id, Some(500_000_000)).await?;  // 0.5 SOL, or None to sweep
let result = ponk.exit(&id).await?;            // stop, close, sweep everything
println!("swept to {:?} sig {:?}", result.destination, result.signature);
```

## Agents on EVM chains

Agents run on Solana and on Ethereum, Arbitrum, Base, BNB Chain and Robinhood
Chain. The chain words are `solana`, `ethereum`, `arbitrum`, `base`, `bsc` and
`robinhood`; the EVM venues are `uniswap_v2`, `uniswap_v3`, `uniswap_v4`
(Ethereum, Arbitrum, Robinhood Chain, Elysium), `pancakeswap_v2`, `pancakeswap_v3`,
`pancakeswap_infinity_cl`, `pancakeswap_infinity_bin` (BNB Chain) and
`aerodrome_slipstream`,
`aerodrome_classic` (Base). `ponk::evm` holds those tables and the id helpers.

```rust
use ponk::{evm, Client, NewAgent};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
let ponk = Client::new(ponk::DEFAULT_BASE_URL, std::env::var("PONK_API_KEY")?)?;

// 1. Pools on BNB Chain. No key needed for this read.
let board = ponk.evm_pools("bsc", Some("pancakeswap_v3")).await?;
let fees = |p: &ponk::EvmPool| p.fees.as_ref().and_then(|f| f.h24).unwrap_or(0.0);
let pool = board.pools.iter().max_by(|a, b| fees(a).total_cmp(&fees(b))).ok_or("no pools")?;
let pool_id = pool.address.clone().ok_or("no id")?;

// 2. What the first open costs, and the rates this key's agents pay.
let cost = ponk.evm_open_cost("bsc", "pancakeswap_v3", Some(&pool_id), None).await?;
println!("{:?} BNB", cost.min_open_wei.as_deref().and_then(evm::wei_to_native));

// 3. Create. The range is fractions: 0.05 is 5% either side of the price.
let wallet = ponk.whoami().await?.wallet_address.ok_or("no wallet")?; // your Solana login wallet
let new = NewAgent::evm_range("bnb agent", wallet, "bsc", "pancakeswap_v3", pool_id, 0.05, 0.05)?
    .stake(true) // farm CAKE
    .dry_run(false);
let agent_id = ponk.create_evm_agent(&new).await?.id.ok_or("no id")?;

// 4. Fund it and sign for it, with your own wallets.
println!("send BNB to {:?}", ponk.create_agent_wallet(&agent_id).await?.address);
println!("then sign: {:?}", evm::fund_link(&agent_id, Some("bsc")));
Ok(())
}
```

`cargo run --example evm` is that flow, creating nothing unless
`PONK_CREATE=1`.

| Method | Route | What it does |
|---|---|---|
| `evm_chains` | `GET /public/evm/chains` | Every chain, its gas coin and its venues. |
| `evm_pools(chain, venue)` | `GET /public/evm/{chain}/board` | The pool board: fee tier, `dynamic_fee`, TVL, volume and LP fees per window, `farm`, `flags()`. |
| `evm_pool(pool_id)` | `GET /public/evm/pools/{id}` | One pool by its CAIP id. |
| `evm_token(token_id)` | `GET /public/evm/tokens/{id}` | One token; the zero address is the gas coin with its price. |
| `evm_open_cost(chain, dex, pool, stake)` | `GET /v1/evm/{chain}/open-cost` | Gas of the first open, the exit reserve, the least to hold, and the fee rates a key's agents pay. `evm_open_cost_public` is the keyless quote. |
| `evm_open_cost_with(chain, &OpenCostQuery)` | `GET /v1/evm/{chain}/open-cost` | The same with a shape quote (`shape`, `ranges`, `amount_usd`, `range_pct`, `side`, `width_ticks`, `agent`): how many ranges the agent would open now and their gas. `evm_open_cost_public_with` is the keyless quote. |
| `create_evm_agent(&NewAgent)` | `POST /v1/agents` | An agent on an EVM chain, from `NewAgent::evm_range` or `NewAgent::evm_full_range`, with `.shape(...)` and `.shape_ranges(...)`. |
| `set_stake_rewards(id, stake)` | `PATCH /v1/agents/{id}/config` | Stake for CAKE or AERO from the next open. |
| `copilot_evm_plan(text)` | `POST /copilot/evm/plans` | Plan one sentence in dollars: `"$200 in the top 5 bnb pools"`. |
| `copilot_evm_plan_shaped(text, shape, one_sided)` | `POST /copilot/evm/plans` | The same with a shape (`spot`, `curve`, `bid_ask`) and a side (`below`, `above`) in the grammar's words; each leg carries `shape`. |
| `copilot_evm_get_plan(id)` | `GET /copilot/evm/plans/{id}` | The plan again. |
| `copilot_evm_start(id)` | `POST /copilot/evm/plans/{id}/start` | One agent per pool, plus `sign_urls` and `fleet_id`. Moves no money. |
| `evm_fleet` | `GET /agents/evm/fleet` | Every EVM agent and what it still needs from you. |

The four pool reads have `_keyed` twins (`evm_pools_keyed` and so on) on the
`/v1` routes, on the key's budget instead of the per-IP limit.

An EVM agent is read and driven by id with the methods every agent uses:
`get_agent` (`chain`), `agent_wallet` (`address`, `native_symbol`,
`balance_wei`, `min_open_wei`, `withdrawable_wei`, `balance_usd`,
`withdrawal_address`, `mandate_status`), `agent_position` (ticks, `bin_step`,
`staked`), `agent_performance` (`farm_rewards` with `apr_basis`, `pnl_note`,
`figures_unavailable`), `agent_decisions`, `agent_value_history`,
`agent_mandate`, `list_positions`, `pause_agent`, `resume_agent`,
`update_config`, `withdraw` and `exit_agent`, which return `tx_hashes`,
`amount_wei`, `received`, `status` and `sentence`.

Units: wei amounts are decimal strings and `evm::wei_to_native` reads one
exactly; USD amounts are decimal strings; `pnl_pct` and `drawdown_pct` on
`AgentPerformance` are fractions on every chain (0.05 is 5%); a figure the
server could not read is `None`, never 0.

The mandate of an EVM agent takes two signatures, your Solana login wallet and
the EVM wallet that will receive withdrawals, and both are made on
ponk.exchange. `evm::fund_link` and `evm::fund_links` build that page's link,
40 agents to a link; this crate reads the mandate's status and never signs.
Revoking a mandate and the exit card are on ponk.exchange too.

**Shapes.** An agent on a range venue takes a liquidity shape
(`evm::SHAPES`: `spot`, `curve`, `bid_ask`, `spot_bid_ask`). On Uniswap v3
on Arbitrum, Ethereum and Robinhood Chain, Uniswap v4 on Arbitrum and
Ethereum, PancakeSwap v3 and Infinity CL on BNB Chain and Aerodrome
Slipstream on Base (`evm::SHAPE_VENUES`) a shape other than Spot opens as
several ranges managed as one position; `ShapeRanges::Auto` chooses the count
from live gas so opening and later closing stays within 3% of the deposit,
`ShapeRanges::Fixed(n)` asks for 1 to 7. Elsewhere the agent keeps the shape
and opens one range. A one-sided range is one side at 0.

```rust
let new = NewAgent::evm_range("weth usdc", me, "arbitrum", "uniswap_v3", pool, 0.05, 0.0)?
    .shape("curve")?
    .shape_ranges(evm::ShapeRanges::Auto)?;
let q = OpenCostQuery { shape: Some("curve".into()), amount_usd: Some(1000.0), ..OpenCostQuery::new("uniswap_v3") };
let cost = ponk.evm_open_cost_with("arbitrum", &q).await?;
```

An agent created with a key pays the API rates: a one-time activation fee on
its first open, a performance fee on the fees it earns, and an exit fee on what
it sends you once it has opened a position, each lower for a wallet holding
$PONK. The exact figures are shown at the confirm step;
`Agent::activation_fee_bps`, `Agent::managed_fee_bps`, `Agent::exit_fee_bps`
and `evm_open_cost` state the rates for you; `withdraw` and `exit_agent` list
what the exit fee took in `exit_fees`.

## Perpetuals on Hyperliquid

A Perpetuals agent is one typed trade, built with `ponk::perpetuals::PerpTrade`
(money and percents as strings, so they stay exact). The server builds the
ticket from live prices and refuses one its gates refuse with a 422 sentence.

```rust,no_run
use ponk::perpetuals::PerpTrade;

#[tokio::main]
async fn main() -> Result<(), ponk::Error> {
    let ponk = ponk::Client::new(ponk::DEFAULT_BASE_URL, std::env::var("PONK_API_KEY").unwrap())?;

    // No key needed for the board.
    let board = ponk.perp_markets(None, Some("volume"), Some(10)).await?;
    println!("{} markets", board.total.unwrap_or_default());

    let trade = PerpTrade::new("ETH", "short", 2, "300", "4").take_profit_pct("8");
    let preview = ponk.preview_perp_agent(&trade).await?;
    if preview.ok != Some(true) {
        println!("{}", preview.sentence.unwrap_or_default());
        return Ok(());
    }
    // A crowded side, a thin market, above 10x, little stop room: warnings,
    // never refusals.
    for w in &preview.warnings {
        println!("Warning: {w}");
    }
    let agent = ponk.create_perp_agent(&trade).await?;
    // Authorize and fund it in the app with your wallet; then:
    let id = agent.id.unwrap_or_default();
    let now = ponk.perp_agent(&id).await?;
    println!("{:?}", now.decision.map(|d| d.sentences));
    ponk.tighten_perp_stop(&id, "2").await?;
    Ok(())
}
```

Leverage goes up to the market's own maximum on Hyperliquid (`max_leverage`
on the board). Two warnings need the user to acknowledge them: leverage above
10x, and the stop-room warning, when the stop is inside the liquidation price
but liquidation is closer than twice the stop's distance (a fast move can
pass liquidation before the stop fills). The user types the acknowledgement,
set as `PerpTrade::confirmation_text`: above 10x the sentence
`perpetuals::HIGH_LEVERAGE_ACK_PHRASE` ("I understand a gap can liquidate
me"), which covers every warning of that trade; at 10x or less the agent's
name. `perpetuals::confirmation_ask(high_leverage, name)` says which. Only
the server knows the stop-room warning, because it reads the live price, so
the preview is the authority: `perpetuals::needs_confirmation(&preview)`
reads its `needs_confirmation`, and `preview.confirmation_warnings` is what
to show. `perpetuals::needs_confirmation(n)` with a leverage answers only the
above-10x half. Without it the server answers 422 with the warnings and
creates nothing. A stop at or past
the liquidation price is refused, naming a stop that would work. The user's
stop is never loosened and Liquidation Guard never moves it. Once the trade is
in profit the agent moves it to break-even and then trails it, only ever
toward profit. Liquidation Guard judges the user's stop against the
real liquidation price, places a stop of its own only when the user's would
fire too close to liquidation or past it (or none rests), keeps one, moves
only its own if it must re-place it, and cancels it once the user's stop
fires first with room again. With two stops resting, the one that fires first is the
position's stop. Preview first is how a client shows the user the warnings:
never set a confirmation the user has not been shown the preview's
`confirmation_warnings` for. Break-even and the trailing stop are on unless
`PerpTrade::break_even(false)` or `PerpTrade::trail(false)`;
`PerpTrade::trail_fraction(0.05)` sets the trail 5% behind the best price.
The preview answers them with `break_even_at_px` and `trail_starts_at_px`.

```rust,no_run
use ponk::perpetuals::{self, PerpTrade};

// `typed` is what the user typed after reading the warnings: "BTC 5x".
async fn acknowledged(ponk: &ponk::Client, typed: String) -> Result<(), ponk::Error> {
    let trade = PerpTrade::new("BTC", "long", 5, "200", "4").name("BTC 5x");
    let preview = ponk.preview_perp_agent(&trade).await?;
    let trade = if perpetuals::needs_confirmation(&preview) {
        for w in &preview.confirmation_warnings {
            println!("{w}");
        }
        trade.confirmation_text(typed)
    } else {
        trade
    };
    let agent = ponk.create_perp_agent(&trade).await?;
    println!("{:?}", agent.warnings);
    Ok(())
}
```

The ticket (`preview.ticket`, `agent.ticket_figures`, a plan leg's `ticket`)
carries `needs_confirmation`, `stop_room_warning` and `atr_warning`, and
`perp_agent(id).config.warnings` is what the agent was warned about when it
was created. `perp_say_confirmed(text, typed)` sends what the user typed at
any leverage.

`perp_agent(id).sol_funding` is set when the agent can be funded from a
Solana wallet (below), and an exit's `solana_payout` names the Solana wallet
a Solana-payout agent pays. A close, a stop move or an exit wakes the agent
to act at once rather than at its next scheduled check.
`delete_agent(id)` on a Perpetuals agent is refused (409) while its
Hyperliquid account holds a position or $0.01 or more, or a withdrawal is on
its way: exit first. A practice agent always deletes.

Public reads, no key: `perp_order_book("BTC", Some(3))` is one market's book
(bids and asks best first, mid, spread) and `perp_results(None, Some(20))` is
Ponk's live Perpetuals agents' real trades, anonymous unless an owner shows a
name. In the CLI: `ponk perpetuals book BTC --sig-figs 3` and
`ponk perpetuals results --market BTC`.

Prices move. When an agent's decision feed says
`perp_entry_needs_acknowledgement` ("Not opened yet: ..."), its trade now
raises a warning (liquidation less than twice the stop away) that was not
acknowledged when it was set up, and nothing opens until it is.
`perp_acknowledge(id, None)` answers the warnings to show the user
(`confirmation_warnings`) and what they type (with `high_leverage` the
sentence, otherwise `name`), changing nothing; the same call with
`Some(typed)`, exactly as the user typed it (never filled in for them),
acknowledges them, and the agent opens on its next check with the
stop the user chose. `perp_agent(id).config.acknowledged` lists the kinds
acknowledged (`high_leverage`, `stop_room`).

```rust,no_run
// `typed` is what the user typed after reading the warnings.
async fn acknowledge(ponk: &ponk::Client, id: &str, typed: &str) -> Result<(), ponk::Error> {
    let ask = ponk.perp_acknowledge(id, None).await?;
    if ask.needs_confirmation == Some(true) {
        for w in &ask.confirmation_warnings {
            println!("{w}");
        }
        let done = ponk.perp_acknowledge(id, Some(typed)).await?;
        println!("{}", done.sentence.unwrap_or_default());
    }
    Ok(())
}
```

A fleet from one sentence: `copilot_perp_plan`, then `copilot_perp_start`,
which moves no money and returns `sign_url`. A leg with `needs_confirmation`
(above 10x, or the stop-room warning, its `confirmation_warnings` say which)
starts only through `copilot_perp_start_confirmed` with
what the user typed by leg index: above 10x the sentence, otherwise the
leg's `name` as the plan prints it. `copilot_tighten_agent_stops` answers
each agent's sentence in `answers`. Funding an agent waits for its
authorization, which sets the address its withdrawals go to.

`pause_agent` and `resume_agent` work on a Perpetuals agent: paused, it opens
nothing new and its resting stop and Liquidation Guard keep running.
Authorizing the agent is a wallet signature in the app and has no method
here.

### Funding from a Solana wallet and Solana payouts

Where `sol_funding` is set, the owner's Solana wallet can fund a live mainnet
agent with SOL or USDC, arriving as USDC on its Hyperliquid account through
Relay. These are WALLET SESSION routes: each method takes the owner's session
token as `session` and never sends the client's API key there, because the
deposit is the owner's own signature.

```rust
let q = ponk.perp_sol_fund_prepare(&session, &id, "SOL", "2.5").await?;
// q.transaction: base64, already simulated. Sign it in the wallet, do not send.
let sent = ponk.perp_sol_fund_submit(&session, &id, q.funding_id.as_deref().unwrap_or_default(), &signed_b64).await?;
for d in ponk.perp_sol_fundings(&session, &id).await? {
    println!("{:?} {:?}", d.status, d.sentence);
}
for p in ponk.perp_sol_payouts(&session, &id).await? {
    println!("{:?} {:?} {:?}", p.amount_usd, p.status, p.mint_tx);
}
```

A `submit` answered `unknown` is read again, never sent twice. Each ledger
withdrawal carries its `solana_payout` (`sent`, `burned`, `attested`,
`delivered`, with `mint_tx` once delivered).

### Custom rules (switched off for accounts)

Built and switched off: these routes answer 404 until Ponk turns custom rules
on. `PerpTrade::rules(json)` runs an agent on a rule set (its `direction` may
then be `both`), `perp_agent_rules` and `set_perp_agent_rules` read and
replace one, `validate_custom_rules` checks one creating nothing, and the
Jupiter order rules (`order_rules`, `create_order_rule`, `update_order_rule`,
`delete_order_rule`) prepare orders and send the owner a link to sign, never
placing one. Every rule action goes through the signed mandate, the risk
checks and Liquidation Guard, and a stop only ever tightens.

### The hedged LP agent (not enabled for accounts yet)

An LP agent with a linked Perpetuals agent that shorts its volatile token on
Hyperliquid. Built and switched off: `hedge_preview(&HedgePreviewRequest)`,
`hedge`, `set_hedge(id, &HedgeSettings)` and `hedge_off` answer 404 until
Ponk turns it on.

## Chains on the boards and trackers

The agents leaderboard, Calls, the X Tracker and the Wallet Tracker cover
Solana, BNB Chain, Base, Ethereum, Arbitrum, Robinhood Chain and Elysium. The 0.15.0
signatures are kept; the `_on` twins take `chains` (chain ids, or `["all"]`;
`None` is every chain, or the saved filter on a signed-in read), and the query
structs carry `chains`. Every answer has `chains`, the ids it covers. A token
is a Solana mint or an EVM token id, a wallet a Solana or an EVM address.

```rust
let board = ponk.leaderboard_on(Some("7d"), Some(&["bsc"])).await?;   // ranks from 1
let cake = ponk::evm::token_id("bsc", "0x0E09FaBB73Bd3Ade0a17ECC321fD13a19e81cE82")?;
let token = ponk.x_token(&cake).await?;                               // chain, price_source
let calls = ponk
    .calls_feed_with(&CallsFeedQuery { mint: Some(cake), ..Default::default() })
    .await?;
ponk.set_feed_prefs(&FeedChains::All).await?;                         // trade key
```

| Method | Route |
|---|---|
| `leaderboard_on(window, chains)` | `GET /public/agents-leaderboard` |
| `calls_feed_with(&CallsFeedQuery)` | `GET /public/calls` |
| `top_calls_on(days, limit, source, chains)` | `GET /public/calls/top` |
| `callers_board_on(days, source, chains)` | `GET /public/calls/callers` |
| `x_feed(&XFeedQuery)` (`chains`, `first_calls`) | `GET /public/x/feed` |
| `x_trending_on(window, limit, chains)` | `GET /public/x/trending` |
| `x_callers_on(days, chains)` | `GET /public/x/callers` |
| `wallets_feed` / `wallet_activity` (`WalletFeedQuery.chains`) | `GET /public/wallets/feed`, `/{address}/activity` |
| `weekly_recap_typed()` | `GET /v1/recap/weekly` |
| `feed_prefs()` / `set_feed_prefs(&FeedChains)` | `GET` / `PATCH /v1/feed-prefs` |

`XPost.tokens` is `Vec<XPostToken>` from 0.16.0 (it was `Vec<XTokenRef>`):
each token carries `chain`, and `chains` when the address is a token on
several chains.

## Ponkfolio: wallets, swaps and the Payments agent

The wallet data plane needs no key, and the client never sends one there.
`prepare_swap` returns an unsigned transaction, EVM steps or a PSBT for your
own wallet to sign and send: the crate never signs or broadcasts.

```rust,no_run
use ponk::{Client, PayRequest, PrepareSwapRequest, SwapQuoteRequest};

# async fn run() -> ponk::Result<()> {
let ponk = Client::public(ponk::DEFAULT_BASE_URL)?;
let p = ponk.wallet_portfolio(&["solana:GYdJ...", "base:0x1111..."]).await?;
println!("{:?}", p.total_usd); // None when a holding could not be priced

let q = ponk
    .swap_quote(&SwapQuoteRequest {
        to_chain: Some("base".into()),
        ..SwapQuoteRequest::new("solana", "EPjF...", "0x8335...", "100000000")
    })
    .await?;
let tx = ponk.prepare_swap(&PrepareSwapRequest::new(q.id.clone().unwrap(), "GYdJ...")).await?;
// your wallet signs and sends tx; then:
let s = ponk.swap_status(q.id.as_deref().unwrap(), "<signature>").await?;

// The Payments agent: real USDC, sent at once, so `confirm` must be true.
let ponk = Client::new(ponk::DEFAULT_BASE_URL, "ponk_live_...")?;
let r = ponk.pay(&PayRequest::to_address("GYdJ...", 5.0), true).await?;
if r.needs_approval() { /* the owner approves or declines in the app */ }
# let _ = (tx, s); Ok(()) }
```

`pay` with `confirm: false`, or a malformed request, is refused with
`Error::InvalidArgument` and nothing is sent. Over the owner's limits a
payment waits for approval in the Ponkfolio app; approving, declining,
limits and withdrawals are not in the crate. An `unknown` result is read
with `get_payment` before anything is retried.

## What a key cannot do

Three limits are structural. They are properties of how custody works in ponk,
not settings that can be turned off.

* **It cannot sign with your connected wallet.** Non-custodial actions still
  need your signature in the app. This crate can read their state, not produce
  the signature.
* **It cannot mint a custody mandate, and it cannot revoke one.** The mandate
  is a wallet signature over an exact text, produced in the app with your
  wallet connected. What a `trade` key can do is use a mandate that already
  exists: `set_autonomous(id, true)` turns autonomous signing on for an agent
  whose own agent wallet holds an active, unexpired mandate, and
  `set_autonomous(id, false)` turns it off at any time. Turning it off does
  not revoke the mandate, so a later `true` can re-arm the agent until the
  mandate expires. So: create the agent here if you like, sign its mandate
  once in the app, and from then on this crate can drive it.
* **It cannot act on an agent that holds no wallet of its own.** `compound`,
  `withdraw`, `exit` and `agent_wallet` operate on the isolated wallet an
  autonomous agent owns. A self-custody agent has no such wallet, so those four
  do not apply to it. Reads, pause, resume, dry-run and mode do.

`withdraw` and `exit` have no destination parameter and cannot be given one.
The server locks the destination to the wallet that owns the agent. A stolen
key can move your funds home. It cannot move them anywhere else.

## Methods

| Method | Endpoint | Needs |
| --- | --- | --- |
| `health()` | `GET /health` | nothing |
| `pool(dex, address)` | `GET /pools/{dex}/{address}` | nothing |
| `range_cost(dex, address, total_bins)` | `GET /pools/{dex}/{address}/range-cost?bins=N` | nothing |
| `ponk_perks(wallet)` | `GET /public/ponk/perks/{address}` | nothing |
| `leaderboard(window)` | `GET /public/agents-leaderboard?window=` | nothing |
| `public_agent(slug)` | `GET /public/agents/{slug}` | nothing |
| `public_agent_value_history(slug, range)` | `GET /public/agents/{slug}/value-history` | nothing |
| `public_points_leaderboard(limit, offset)` | `GET /public/points/leaderboard` | nothing |
| `resolve_referral(code)` | `GET /public/referral/{code}` | nothing |
| `agents_activity()` | `GET /public/agents-activity` | nothing |
| `ponkillionaires_week()` | `GET /public/ponkillionaires/week` | nothing |
| `wallet_networks()` | `GET /dex/networks` | nothing (no key sent) |
| `wallet_portfolio(&[entries])` | `GET /dex/portfolio?wallets=` | nothing (no key sent) |
| `swap_quote(&SwapQuoteRequest)` | `GET /dex/quote` | nothing (no key sent) |
| `prepare_swap(&PrepareSwapRequest)` | `POST /dex/swap/prepare` | nothing (no key sent) |
| `swap_status(quote_id, tx_hash)` | `GET /dex/swap/status` | nothing (no key sent) |
| `payments_agent()` | `GET /v1/pay/agent` | key |
| `pay(&PayRequest, confirm)` | `POST /v1/pay` | key |
| `list_payments(status, limit)` | `GET /v1/pay/requests` | key |
| `get_payment(id)` | `GET /v1/pay/requests/{id}` | key |
| `registry()` | `GET /public/registry` | nothing |
| `wallet_history(address, range)` | `GET /public/wallet/{address}/history` | nothing |
| `x_feed(&XFeedQuery)` | `GET /public/x/feed` | nothing |
| `x_trending(window, limit)` | `GET /public/x/trending?window=1h\|24h` | nothing |
| `x_callers(days)` | `GET /public/x/callers` | nothing |
| `x_token(mint)` | `GET /public/x/token/{mint}` | nothing |
| `x_accounts()` | `GET /public/x/accounts` | nothing |
| `x_status()` | `GET /public/x/status` | nothing |
| `wallets_feed(&WalletFeedQuery)` | `GET /public/wallets/feed` | nothing |
| `wallets_defaults()` | `GET /public/wallets/defaults` | nothing |
| `wallets_status()` | `GET /public/wallets/status` | nothing |
| `wallet_activity(address, &WalletFeedQuery)` | `GET /public/wallets/{address}/activity` | nothing |
| `whoami()` | `GET /v1/me` | `read` |
| `perp_markets(q, sort, limit)` | `GET /public/perp/markets` | nothing |
| `perp_market(market)` | `GET /public/perp/markets/{id}` | nothing |
| `perp_candles(market, interval, bars)` | `GET /public/perp/markets/{id}/candles` | nothing |
| `perp_funding_history(market, days)` | `GET /public/perp/markets/{id}/funding` | nothing |
| `perp_wallet(address)` / `perp_wallet_pnl(address)` | `GET /public/wallets/{address}/perp`, `/perp/pnl` | nothing |
| `perp_book(market)` | `GET /public/wallets/perp/book` | nothing |
| `perp_parse(text)` | `POST /public/perp/parse` | nothing |
| `perp_agents()` / `perp_agent(id)` | `GET /v1/perp-agents`, `/{id}` | `read` |
| `perp_agent_balances(id)` / `perp_agent_ledger(id)` / `perp_agent_decisions(id)` / `perp_agent_exit_card(id)` | `GET /v1/perp-agents/{id}/balances`, `/ledger`, `/decisions`, `/exit-card` | `read` |
| `perp_agent_rules(id)` / `set_perp_agent_rules(id, Option<&rules>)` | `GET`/`PUT /v1/perp-agents/{id}/rules` (switched off for accounts: 404) | `read` / `trade` |
| `validate_custom_rules(target, &config, direction, max_position_usd)` | `POST /v1/custom-rules/validate` | `read` |
| `order_rules()` / `create_order_rule(name, &config)` / `update_order_rule(id, name, config, status)` / `delete_order_rule(id)` | `/v1/order-rules` (switched off for accounts: 404) | `read` / `trade` |
| `hedge_preview(&HedgePreviewRequest)` / `hedge(id)` / `set_hedge(id, &HedgeSettings)` / `hedge_off(id)` | `/v1/agents/hedge/preview`, `/v1/agents/{id}/hedge` (not enabled for accounts yet: 404) | `read` / `trade` |
| `perp_sol_fund_prepare(session, id, asset, amount)` / `perp_sol_fund_submit(session, id, funding_id, signed_tx)` | `POST /perp-agents/{id}/fund/solana/prepare`, `/submit` | wallet session |
| `perp_sol_fundings(session, id)` / `perp_sol_payouts(session, id)` | `GET /perp-agents/{id}/fund/solana`, `/payouts/solana` | wallet session |
| `exit_fee(session, id)` / `agent_exit_card(session, id)` | `GET /agents/{id}/exit-fee`, `/exit-card` | wallet session |
| `position_close_card(session, signature)` | `GET /positions/close-card/{signature}` | wallet session |
| `preview_perp_agent(&PerpTrade)` | `POST /v1/perp-agents/preview` | `read` |
| `create_perp_agent(&PerpTrade)` | `POST /v1/perp-agents` | `trade` |
| `perp_say(text, confirm)`, `perp_say_confirmed(text, name)` | `POST /v1/perp-agents/say` | `trade` |
| `close_perp_agent(id, true)` / `tighten_perp_stop(id, pct)` / `exit_perp_agent(id, true)` | `POST /v1/perp-agents/{id}/close`, `/stop`, `/exit` | `trade` |
| `perp_acknowledge(id, confirmation_text)` | `POST /v1/perp-agents/{id}/acknowledge` | `trade` |
| `copilot_perp_plan(text, practice)` / `copilot_perp_get_plan(id)` | `POST /copilot/perp/plans`, `GET /copilot/perp/plans/{id}` | nothing (a key to start it later) |
| `copilot_perp_start(id)` | `POST /copilot/perp/plans/{id}/start` | `trade` |
| `copilot_tighten_agent_stops(fleet_id, pct)` | `POST /copilot/fleets/{id}/stop-rule` | `trade` |
| `copilot_pause_fleet(fleet_id)` / `copilot_resume_fleet(fleet_id)` | `POST /copilot/fleets/{id}/pause`, `/resume` | `trade` |
| `list_agents()` | `GET /v1/agents` | `read` |
| `get_agent(id)` | `GET /v1/agents/{id}` | `read` |
| `agent_performance(id)` | `GET /v1/agents/{id}/performance` | `read` |
| `agent_position(id)` | `GET /v1/agents/{id}/position` | `read` |
| `agent_value_history(id, range)` | `GET /v1/agents/{id}/value-history` | `read` |
| `agent_decisions(id, hours, limit)` | `GET /v1/agents/{id}/decisions`, raw JSON | `read` |
| `agent_wallet(id)` | `GET /v1/agents/{id}/wallet` | `read` |
| `agent_mandate(id)` | `GET /v1/agents/{id}/mandate` | `read` |
| `list_positions()` | `GET /v1/positions` | `read` |
| `list_logs(limit)` | `GET /v1/logs` | `read` |
| `get_public_link(id)` | `GET /v1/agents/{id}/public-link` | `read` |
| `list_follows()` | `GET /v1/follows` | `read` |
| `points()` | `GET /v1/points` | `read` |
| `points_leaderboard(limit, offset)` | `GET /v1/points/leaderboard` | `read` |
| `referral()` | `GET /v1/referral` | `read` |
| `creator_dashboard(days)` | `GET /v1/referral/creator` | `read` |
| `check_handle(handle)` | `GET /v1/referral/handle/check` | `read` |
| `get_json(path)` | any GET | `read` |
| `create_agent(&NewAgent)` | `POST /v1/agents` (copy an agent with `row.copy.to_new_agent(name, wallet)`) | `trade` |
| `optimize_draft(&draft)` | `POST /v1/agents/optimize-draft`, raw JSON | `trade` |
| `set_autonomous(id, bool)` | `POST /v1/agents/{id}/autonomous` | `trade` |
| `pause_agent(id)` | `POST /v1/agents/{id}/pause` | `trade` |
| `resume_agent(id)` | `POST /v1/agents/{id}/resume` | `trade` |
| `set_dry_run(id, bool)` | `POST /v1/agents/{id}/dry-run` | `trade` |
| `set_mode(id, mode)` | `POST /v1/agents/{id}/mode` | `trade` |
| `update_config(id, &patch)` | `PATCH /v1/agents/{id}/config` | `trade` |
| `update_exits(id, tp_sl, automation)` | `POST /v1/agents/{id}/exits` | `trade` |
| `set_auto_compound(id, on, min_base_units, min_usd)` | `POST /v1/agents/{id}/auto-compound` | `trade` |
| `share_agent(id, hide_usd, show_onchain)` | `POST /v1/agents/{id}/public-link` | `trade` |
| `unshare_agent(id)` | `DELETE /v1/agents/{id}/public-link` | `trade` |
| `follow(slug)` / `unfollow(slug)` | `POST` / `DELETE /v1/follows/{slug}` | `trade` |
| `claim_handle(handle)` | `POST /v1/referral/handle` | `trade` |
| `compound(id)` | `POST /v1/agents/{id}/compound` | `trade` |
| `withdraw(id, lamports)` | `POST /v1/agents/{id}/withdraw` | `trade` |
| `exit(id)` | `POST /v1/agents/{id}/exit` | `trade` |
| `create_agents(&[NewAgent], create_wallets)` | `POST /v1/agents/batch` | `trade` |
| `fund_prepare(&[FundRequest])` | `POST /v1/agents/fund/prepare`, unsigned transactions | `trade` |
| `exit_agents(&ids)` / `exit_all_agents()` | `POST /v1/agents/batch/exit` | `trade` |
| `withdraw_agents(&ids)` / `withdraw_all_agents()` | `POST /v1/agents/batch/withdraw` | `trade` |
| `claim_agents(&ids, destination)` / `claim_all_agents(destination)` | `POST /v1/agents/batch/claim` | `trade` |
| `agent_positions(id)` | `GET /v1/agents/{id}/positions` | `read` |
| `agent_action(id, action, body)` | `POST /v1/agents/{id}/actions/{action}` | `trade` |
| `get_batch(batch_id)` | `GET /v1/agents/batch/{batch_id}` | `read` |
| `fleet(offset, limit)` / `fleet_all(limit)` | `GET /v1/agents/fleet` | `read` |
| `create_agent_wallet(id)` | `POST /v1/agents/{id}/wallet` | `trade` |
| `rebalance(id, &RebalanceRequest)` | `POST /v1/agents/{id}/rebalance` | `trade` |
| `collect_fees(id, destination)` | `POST /v1/agents/{id}/collect-fees` | `trade` |
| `rename_agent(id, name)` / `delete_agent(id)` | `PATCH` / `DELETE /v1/agents/{id}` | `trade` |
| `agent_proof(id, hours)` / `agent_range_history(id, range)` | `GET /v1/agents/{id}/proof`, `/range-history` | `read` |
| `custody_withdraw(lamports)` / `custody_exit()` | `POST /v1/custody/withdraw`, `/exit` | `trade` |
| `portfolio()` / `portfolio_history(range)` | `GET /v1/portfolio`, `/history` | `read` |
| `list_transactions(limit)` / `list_risk_events(limit)` | `GET /v1/transactions`, `/v1/risk-events` | `read` |
| `list_fees(limit)` / `fee_summary()` | `GET /v1/fees`, `/v1/fees/summary` | `read` |
| `list_notifications(status, limit)` / `unread_notifications()` | `GET /v1/notifications`, `/unread-count` | `read` |
| `mark_all_notifications_read()` / `mark_notification_read(id)` / `dismiss_notification(id)` | `POST /v1/notifications/...` | `trade` |
| `list_recommendations(status, limit)` / `get_recommendation(id)` | `GET /v1/recommendations` | `read` |
| `review_` / `approve_` / `dismiss_recommendation(id)` / `snooze_recommendation(id, minutes)` | `POST /v1/recommendations/{id}/...` | `trade` |
| `notify_settings()` / `update_notify_settings(&NotifySettings)` | `GET` / `PUT /v1/notify-settings` | `read` / `trade` |
| `list_presets()` / `create_preset(&NewPreset)` / `update_preset(id, &NewPreset)` / `delete_preset(id)` | `/v1/presets` | `read` / `trade` |
| `plan_orders(&[OrderIntent], &[OrderRef], cancel_all)` | `POST /v1/orders/plan`, one sign link | `read` |
| `orders_challenge(kind)` / `orders_verify_message(sig)` / `orders_verify_transaction(tx)` / `orders_refresh(t)` / `orders_logout(t)` | `POST /v1/orders/auth/*` | `read` |
| `order_mint_support(&mints)` | `GET /v1/orders/mint-support` | `read` |
| `craft_order_deposit(session, in, out, amount, type, sub)` | `POST /v1/orders/deposit/craft`, unsigned | `trade` |
| `create_price_order(session, &body)` / `create_dca_order(session, &body)` | `POST /v1/orders/price`, `/dca` | `trade` |
| `cancel_order(session, family, id)` / `confirm_order_cancel(session, family, id, tx, request_id)` | `POST /v1/orders/{family}/{id}/cancel`, `/confirm-cancel` | `trade` |
| `cancel_orders(session, &refs, all)` / `confirm_order_cancels(session, &items)` | `POST /v1/orders/cancel`, `/confirm-cancel` | `trade` |
| `list_orders(session, family, state, limit)` | `GET /v1/orders` | `read` |
| `copy_source` / `follow_leader` / `update_follow` / `unfollow_leader` / `answer_follow_offer` | `/v1/agents/{id}/copy-source`, `/follow`, `/follow/offer` | `trade` |
| `follow_status(id)` / `list_copy_follows()` / `copy_log(id)` | `GET /v1/agents/{id}/follow`, `/v1/copy-follows`, `/copy-log` | `read` |
| `follow_leaders(&ids, auto, unfollow)` / `follow_many(&slugs, unfollow)` | `POST /v1/agents/follow/batch`, `/v1/follows/batch` | `trade` |
| `wallet_follow(id, &WalletFollowRequest)` / `unfollow_wallet(id)` / `answer_wallet_offer(id, accept)` | `/v1/agents/{id}/wallet-follow` | `trade` |
| `copy_referral(key)` / `attach_copy_referral(key)` | `GET` / `POST /v1/copy-referral/{key}` | `read` / `trade` |
| `agent_rebalance_prepare` / `_prepare_split` / `_prepare_open` / `agent_rebalance_mark` | `POST /v1/agents/{id}/rebalance/*`, unsigned | `trade` |
| `agent_fees_prepare` / `agent_fees_mark` / `agent_fees_confirm` | `POST /v1/agents/{id}/collect-fees/*` | `trade` |
| `position_open_prepare` / `position_mark_tx` / `position_rebalance_split` / `position_rebalance_open` / `position_rebalance_tick` / `position_compound_prepare` / `position_claim_prepare` | `POST /v1/positions/...`, unsigned | `trade` |
| `lp_withdraw_prepare(dex, pool, position, bps)` | `POST /v1/lp/{dex}/withdraw/prepare` | `trade` |
| `reclaim_wsol_prepare()` / `stranded_positions()` / `cleanup_position_prepare(pos)` | `/v1/wallet/...` | `trade` / `read` |
| `positions_sync(&filter)` / `share_position_telegram(&card)` | `POST /v1/positions/sync`, `/share-telegram` | `trade` |
| `clouds_referrals()` / `clouds_referral_claim_prepare(pool)` | `/v1/clouds/referrals` | `read` / `trade` |
| `call_preview(mint)` / `post_call(mint, text)` / `delete_call(id)` | `/v1/calls` | `read` / `trade` |
| `push_settings` / `set_push_prefs` / `push_subscribe` / `push_unsubscribe` / `push_test` | `/v1/push` | `read` / `trade` |
| `pnl_card` / `set_pnl_card` / `referral_card` / `set_referral_card` | `/v1/pnl-card`, `/v1/referral-card` | `read` / `trade` |
| `set_referral_code` / `add_referral_code` / `apply_creator` | `POST /v1/referral/code`, `/codes`, `/creator/apply` | `trade` |
| `leaderboard_privacy` / `set_leaderboard_privacy(&PrivacyRequest)` / `agent_visibility` / `set_agent_visibility` | `/v1/leaderboard-privacy`, `/v1/agents/{id}/leaderboard-visibility` | `read` / `trade` |
| `clear_logs()` | `DELETE /v1/logs` | `trade` |
| `weekly_recap()` / `my_ponkillionaires()` / `telegram_status()` | `GET /v1/recap/weekly`, `/v1/ponkillionaires`, `/v1/telegram` | `read` |
| `rank_presets(&RankRequest)` | `POST /v1/presets/rank` | `read` |

The order calls take the caller's Jupiter access token as `session` and send
it as `X-Jupiter-Session` on that one request (`JUPITER_SESSION_HEADER`); the
client never keeps it. Create and confirm take the fund timeout, and a 504
`outcome_unknown` there means the transaction may have landed: read
`list_orders` before anything else, never retry blindly. Every prepare returns
an UNSIGNED `Prepared` for your own wallet; this crate never signs.

`fund_prepare` returns UNSIGNED transactions and this crate never signs them:
open each of `plan.sign_urls` on ponk.exchange with your wallet connected, or
sign `unsigned_tx_b64` in wallet software you control. A batch keeps running
on the server after its response; poll `get_batch` until `running == 0`.

The first four need no key at all: `Client::public(base_url)` reaches them and
nothing else. `pool`, `range_cost` and `ponk_perks` are rate limited per IP.
`range_cost` is Meteora DLMM only (any other venue answers 422), takes the
TOTAL bin count centred on the active bin, and clamps a width past the venue's
ceiling rather than refusing it, with `clamped` saying so. `health()` returns its report even when the API answers 503,
because which component is down is the whole point of that call. `get_json` is
the escape hatch for a route or a field added to the API after this version.

This crate covers the key-authenticated `/v1` API plus those public reads,
and webhook verification in `ponk::webhooks`. What stays behind a wallet
session, by design, is minting a custody mandate, API keys, registering
webhooks and linking Telegram.

## The mandate expires

A custody mandate carries a hard expiry, 30 days by default for the grant the
app asks you to sign. Lapsing is a clock fact with no transaction behind it:
the agent keeps ticking and every signature it asks for is denied, so it looks
exactly like an agent with nothing to do. Read it rather than assume it:

```rust
let m = ponk.agent_mandate(&id).await?;       // 404: no active grant
if m.status.as_deref() == Some("expired") {
    // Renew it in the app. Withdraw and exit keep working meanwhile.
}
println!("{:?} seconds left", m.seconds_remaining);  // negative once lapsed
```

A fund call can return `Ok` and still have done nothing: a mandate denial on
`compound` arrives as a 200 whose receipt has `signature: None` and a failed
`status`. Read the receipt, never just the `Ok`.

## Webhooks

Register an endpoint from a signed-in session with `POST /me/webhooks`
(`{"url": "https://...", "event_kinds": ["mandate_expiring", "mandate_expired"]}`,
or omit `event_kinds` for everything). Those routes take a wallet session, not
an API key, so this crate cannot register one. The create response carries the
`whsec_...` signing secret. Then verify every delivery against the RAW request
bytes:

```rust
use ponk::webhooks::verify;

// `signature` is the X-Ponk-Signature header value (ponk::webhooks::SIGNATURE_HEADER).
fn receive(raw_body: &[u8], signature: Option<&str>, secret: &str) -> u16 {
    let Some(sig) = signature else {
        return 400;
    };
    match verify(raw_body, sig, secret) {
        Ok(event) => {
            println!("{} for agent {:?}", event.event, event.agent_id);
            200                       // only a 2xx counts as delivered
        }
        Err(_) => 400,                // do not act on the body
    }
}
```

`X-Ponk-Signature` is `t=<unix>,v1=<hex HMAC-SHA256(secret, "<t>.<raw body>")>`.
`verify` checks it in constant time and refuses a timestamp more than 300
seconds from now; `verify_at` takes your own window and clock. Verify the bytes
you received, not a re-serialization of the parsed JSON, which is not
guaranteed to reproduce them. `X-Ponk-Delivery` stays the same across retries
of one delivery, so deduplicate on it. `webhooks::EVENT_KINDS` lists the 18
kinds this release knows; `verify` accepts any kind, so a newer one is still
handed to you.

## Errors

Every error carries the same envelope:

```json
{"error": {"code": "conflict", "message": "exit already running", "request_id": "..."}}
```

`Error::Api(ApiError)` holds it with the status. `ApiError::kind()` gives the
group to branch on, and `code` is kept verbatim because a 422 can carry a risk
code the server added after this crate was written.

| Kind | Status | What to do |
| --- | --- | --- |
| `BadRequest` | 400 | Fix the request. `code` is `invalid_strategy_config` when the config did not match the strategy, and `message` names the field. |
| `Unauthorized` | 401 | Missing, malformed, unknown or revoked key. The last two are deliberately indistinguishable. Do not retry. |
| `Forbidden` | 403 | The key is valid but read-only. Mint a `trade` key. Do not retry. |
| `NotFound` | 404 | No such object, or it belongs to another account. Also deliberately indistinguishable. |
| `Conflict` | 409 | Conflicts with in-flight work, for example an exit already running. Retry after a pause. |
| `Unprocessable` | 422 | Understood but cannot apply, for example compounding an agent with no open position, or `set_autonomous(id, true)` on an agent with no unexpired mandate. |
| `RateLimited` | 429 | Back off and retry. Only the public routes are rate limited; `/v1` never answers 429. |
| `Server` | 5xx | Quote `request_id` to support. |

`ApiError::is_retryable()` answers the common question directly. The other
variants are `Error::Transport` (DNS, connection, TLS, timeout),
`Error::InvalidBaseUrl` and `Error::Decode`.

```rust
use ponk::{Error, ErrorKind};

match ponk.exit(&id).await {
    Ok(result) => println!("swept to {:?}", result.destination),
    Err(e) if e.is_timeout() => {
        // A fund call that times out has NOT necessarily failed: the work
        // keeps running on the server. Exit is idempotent, so calling it
        // again continues it rather than double-sending.
        ponk.exit(&id).await?;
    }
    Err(Error::Api(api)) if api.kind() == ErrorKind::Conflict => {
        // An exit is already running. It will finish on its own.
    }
    Err(e) => return Err(e),
}
```

`compound`, `withdraw` and `exit` send several transactions and wait for each
confirmation, so they can take a minute. They use `fund_timeout` (180s), set
separately from `timeout` (30s) for everything else:

```rust
use std::time::Duration;

let ponk = ponk::Client::builder(ponk::DEFAULT_BASE_URL)
    .api_key(key)
    .timeout(Duration::from_secs(10))
    .fund_timeout(Duration::from_secs(300))
    .build()?;
```

## Reading the numbers

* **A `None` USD figure means unknown, not zero.** An unpriceable pool returns
  `null` rather than a fabricated 0. Render it as a dash. Treating it as zero
  silently understates a position.
* **USD amounts on the agent and position endpoints are strings.** They are
  strings precisely so a float cannot round them. Parse into your decimal type
  before doing arithmetic on money.
* **`claimable_fees_usd` and `fee_pnl_usd` are different numbers.** The first is
  the unclaimed fees sitting on the position right now, the second is lifetime
  fees earned, claimed plus unclaimed. Do not add them.
* **PnL decomposes as Total = Price + Fee**: `pnl_usd`, `price_pnl_usd`,
  `fee_pnl_usd`. `pnl_source` says whether the figures are Meteora's own
  (`meteora_datapi`) or ponk's on-chain valuation (`oracle_estimate`).
* **`cost_basis_estimated`** marks a position ponk did not open. The basis is
  then a first-observation stamp, so lifetime PnL stays `None` instead of
  asserting a gain that contradicts your real numbers.
* **`PoolSnapshot::current_price` is raw**, token-Y base units per token-X base
  unit. `PoolSnapshot::human_price()` applies the decimals, and returns `None`
  rather than a guess when an input is missing.

## Fees

Autonomous agents charge a performance fee on realized yield; no fee is taken
on an unrealized gain. An agent's first open pays a one-time activation fee,
and a withdrawal or an exit from an agent that has opened a position pays an
exit fee on what leaves (lower for a wallet holding $PONK), taken in kind on
every chain; an agent that never opened a position pays
none. `Agent::exit_fee_bps`, `PonkPerks::exit_fee` and, on an EVM withdrawal
or exit, `Withdrawal::exit_fees` state it. There is no charge for a key, for
a call or for depositing. The exact rates are shown at the confirm step and
returned by those fields; read them there rather than from this page.

**An agent created through this API pays the API rate, not the app rate.** The
rate is fixed when the agent is created and follows that agent for its whole
life, including after you enable autonomous mode for it in the app. Read both
rates live rather than hardcoding them:

```rust
let perks = ponk.ponk_perks(&wallet).await?;
println!("app agents {:?}%", perks.managed_agent_fee.and_then(|f| f.effective_percent));
println!("api agents {:?}%", perks.api_agent_fee.and_then(|f| f.effective_percent));
```

`Agent::managed_fee_bps` is the rate that specific agent's skim actually
charges, before any $PONK holder discount.

Two $PONK holder tiers, which do not stack: 1,000,000 PONK takes 10% off
every agent fee, 5,000,000 PONK takes 20% off. `PonkPerks` carries the
wallet's `tier` (`none`, `1m`, `5m`), `next_tier` with the PONK still needed,
every tier, and each fee's rate per tier (`FeeRates::tiers`,
`FeeRates::rate_for("5m")`). `exit_fee(session, id)` states an LP agent's
exit rate with the owner's tier.

## Examples

```bash
PONK_API_KEY=ponk_live_... cargo run --example quickstart
PONK_API_KEY=ponk_live_... cargo run --example leaderboard
PONK_API_KEY=ponk_live_... cargo run --example evm
```

`leaderboard` reads the Top Ponkillionaires board, prints how the top row
would be copied (it creates nothing unless `PONK_COPY=1`), and prints your
points and referral standing.

## Tests

Offline, no network, no fixtures to refresh:

```bash
cargo test --manifest-path rust/Cargo.toml
```
