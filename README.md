<p align="center">
  <img src=".github/banner.png" alt="ponk.exchange - Autonomous Liquidity Management" width="640">
</p>

<p align="center">
  <a href="https://ponk.exchange"><b>ponk.exchange</b></a> &nbsp;·&nbsp;
  <a href="https://ponk.exchange/docs/developers/agents-api">API reference</a> &nbsp;·&nbsp;
  <a href="https://ponk.exchange/settings">Get a key</a> &nbsp;·&nbsp;
  <a href="https://github.com/ponkexchange/ponkexchange">Main repo</a>
</p>

<p align="center">
  <img alt="Python 3.8+" src="https://img.shields.io/badge/python-3.8%2B-blue">
  <img alt="Rust 1.85+" src="https://img.shields.io/badge/rust-1.85%2B-orange">
  <img alt="License Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-green">
  <img alt="Runtime dependencies: none (Python)" src="https://img.shields.io/badge/python%20deps-0-lightgrey">
</p>

---

Official clients for the **ponk public API**. Create and drive liquidity
agents on **Solana, Ethereum, Arbitrum, Base, BNB Chain, Robinhood Chain and Elysium**
and **Perpetuals agents on Hyperliquid**, read their live positions, PnL and
fees, and move funds home, from Python, Rust or the command line.

An agent opens a concentrated position, collects the fees, compounds them, and
moves the range when the price does. Where a venue pays farm rewards it
collects them too: CAKE on PancakeSwap v3 (staked), Infinity CL and Infinity
Bin, AERO on Aerodrome (staked), and the farms and emissions of Meteora DLMM,
Meteora DAMM v2, Orca and Raydium.

| Chain | `chain` | Funded in | Venues (`dex`) |
|---|---|---|---|
| Solana | `solana` | SOL | Meteora DLMM `meteora_dlmm` · Meteora DAMM v2 `meteora_damm_v2` · Orca Whirlpools `orca` · Raydium CLMM `raydium` |
| Ethereum | `ethereum` | ETH | Uniswap v2 `uniswap_v2` · v3 `uniswap_v3` · v4 `uniswap_v4` |
| Arbitrum | `arbitrum` | ETH | Uniswap v2 `uniswap_v2` · v3 `uniswap_v3` · v4 `uniswap_v4` |
| Base | `base` | ETH | Aerodrome Slipstream `aerodrome_slipstream` · Aerodrome Classic `aerodrome_classic` |
| BNB Chain | `bsc` | BNB | PancakeSwap v2 `pancakeswap_v2` · v3 `pancakeswap_v3` · Infinity CL `pancakeswap_infinity_cl` · Infinity Bin `pancakeswap_infinity_bin` |
| Robinhood Chain | `robinhood` | ETH | Uniswap v2 `uniswap_v2` · v3 `uniswap_v3` · v4 `uniswap_v4` |
| Elysium | `elysium` | HYPE | Uniswap v2 `uniswap_v2` · v3 `uniswap_v3` · v4 `uniswap_v4` |

On a full-range venue (Meteora DAMM v2, Uniswap v2, PancakeSwap v2, Aerodrome
Classic) a position is a share of the pool with no range, and an agent there
collects and compounds. You hold your own funds on each chain, and nothing is
bridged: an agent on BNB Chain is funded with BNB you already hold there. These
clients are how you drive all of it from your own code instead of the app.

| | |
|---|---|
| [`python/`](python) | Standard library only. Zero runtime dependencies. |
| [`rust/`](rust) | `reqwest` + `serde`, async, `rustls` by default. |
| [`rust/cli/`](rust/cli) | The `ponk` command line, built on the Rust client. |

## Install

```bash
# Python, from PyPI
pip install ponk

# Python, straight from this repository
pip install "git+https://github.com/ponkexchange/ponk-sdk#subdirectory=python"

# The command line (binary: ponk)
cargo install --git https://github.com/ponkexchange/ponk-sdk ponk-cli
```

```toml
# Rust, Cargo.toml. Cargo finds the `ponk` package inside the repo itself,
# so there is no subdirectory key to set (there is no such key).
[dependencies]
ponk = { git = "https://github.com/ponkexchange/ponk-sdk" }
```

## Get a key

Open [Settings, API keys](https://ponk.exchange/settings) in the app with your
wallet. Name the key, pick **Read only** (`read`) or **Read and act**
(`trade`), and copy the secret.

It is shown once. The server stores only a hash, so it genuinely cannot be
shown again; a lost key is revoked and replaced, not recovered.

A key carries exactly the authority of the wallet that minted it. It can never
see or touch another account, and it cannot mint or revoke keys, so a leaked
key cannot extend or outlive its own revocation.

## Quickstart

<table>
<tr><th align="left">Python</th><th align="left">Rust</th></tr>
<tr valign="top">
<td>

```python
import os
from ponk import PonkClient

ponk = PonkClient(api_key=os.environ["PONK_API_KEY"])

me = ponk.whoami()
print("acting as", me.wallet_address,
      "scope", me.scope)

for a in ponk.list_agents():
    perf = ponk.agent_performance(a.id)
    # None means "could not be priced",
    # never zero. Print a dash, not a
    # number you do not have.
    print(a.name, a.status,
          perf.pnl_usd or "-")
```

</td>
<td>

```rust
use ponk::Client;

#[tokio::main]
async fn main() -> ponk::Result<()> {
    let ponk = Client::new(
        "https://ponk.exchange/api",
        std::env::var("PONK_API_KEY")
            .unwrap(),
    )?;

    for a in ponk.list_agents().await? {
        let p = ponk
            .agent_performance(&a.id)
            .await?;
        println!("{} {:?}", a.name, p.pnl_usd);
    }
    Ok(())
}
```

</td>
</tr>
</table>

## Agents on EVM chains

List the pools on BNB Chain, create an agent on one, and print the link where
your own wallets fund it and sign for it.

<table>
<tr><th align="left">Python</th><th align="left">Rust</th></tr>
<tr valign="top">
<td>

```python
import os
from ponk import PonkClient, fund_link

ponk = PonkClient(api_key=os.environ["PONK_API_KEY"])

board = ponk.evm_pools("bsc", venue="pancakeswap_v3")
pools = [p for p in board.pools
         if p.fees.h24 and not p.flags()]
pool = max(pools, key=lambda p: p.fees.h24)
print(pool.pair, pool.fee_pct, pool.tvl, pool.farm)

cost = ponk.evm_open_cost(
    "bsc", pool.dex, pool=pool.address)
print(cost.min_open_wei, "wei of BNB to open")

agent = ponk.create_evm_agent(
    name="bnb " + pool.pair,
    wallet_address=ponk.whoami().wallet_address,
    chain="bsc",
    dex=pool.dex,
    pool_address=pool.address,
    down_pct=0.05,   # fractions: 5% either side
    up_pct=0.05,
    stake=True,      # farm CAKE
    dry_run=False,
)
wallet = ponk.create_agent_wallet(agent.id)
print("send BNB to", wallet.address)
print("then sign:", fund_link(agent.id, chain="bsc"))
```

</td>
<td>

```rust
use ponk::{evm, Client, NewAgent};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ponk = Client::new(
        ponk::DEFAULT_BASE_URL,
        std::env::var("PONK_API_KEY")?,
    )?;

    let board = ponk
        .evm_pools("bsc", Some("pancakeswap_v3"))
        .await?;
    let fees = |p: &ponk::EvmPool| {
        p.fees.as_ref().and_then(|f| f.h24).unwrap_or(0.0)
    };
    let pool = board.pools.iter()
        .filter(|p| p.flags(0).is_empty())
        .max_by(|a, b| fees(a).total_cmp(&fees(b)))
        .ok_or("no pools")?;
    let id = pool.address.clone().ok_or("no id")?;

    let me = ponk.whoami().await?;
    let new = NewAgent::evm_range(
        format!("bnb {}", pool.pair()),
        me.wallet_address.ok_or("no wallet")?,
        "bsc", "pancakeswap_v3", id,
        0.05, 0.05, // fractions: 5% either side
    )?
    .stake(true) // farm CAKE
    .dry_run(false);
    let agent = ponk.create_evm_agent(&new).await?;
    let agent_id = agent.id.ok_or("no id")?;

    let wallet = ponk.create_agent_wallet(&agent_id).await?;
    println!("send BNB to {:?}", wallet.address);
    println!("then sign: {:?}",
        evm::fund_link(&agent_id, Some("bsc")));
    Ok(())
}
```

</td>
</tr>
</table>

The same from the terminal:

```
ponk evm-pools bsc --venue pancakeswap_v3
ponk create-evm-agent --name "bnb usdt" --chain bsc --dex pancakeswap_v3 \
  --pool eip155:56:0x... --down-pct 0.05 --up-pct 0.05 --stake
```

**Ids are CAIP strings.** A pool is `eip155:<chain id>:0x<address>`; a Uniswap
v4, PancakeSwap Infinity CL or Infinity Bin pool is
`eip155:<chain id>:0x<pool manager>:0x<pool id>`. `pool_id`, `v4_pool_id`,
`token_id` and `parse_evm_id` build and read them. `wallet_address` on an agent
is always your Solana login wallet, which is the account; the agent's own
address on its chain is on `agent_wallet`.

**Units.** Wei amounts are decimal strings (`balance_wei`, `min_open_wei`,
`amount_wei`): they do not fit a float, and `wei_to_native` turns one into
whole ETH or BNB exactly. USD amounts are decimal strings. On
`agent_performance`, `pnl_pct` and `drawdown_pct` are fractions on every chain:
0.05 is 5%. A range is `down_pct` and `up_pct` as fractions too. A figure the
server could not read is null, never 0.

**Your wallets sign, on ponk.exchange.** An agent on an EVM chain acts under a
mandate that takes two signatures: your Solana login wallet, then the EVM
wallet that will receive withdrawals. Those are made in the browser, and
`fund_link` is the page. From code you read `agent_wallet(id).mandate_status`
(`active`, `expired`, `revoked`, or none yet) and `agent_mandate(id)`, and
`evm_fleet()` says what every agent still needs from you. Withdrawals and
exits pay only the address that mandate proved, and `exit_agent` returns the
real amounts that landed there (`amount_wei`, `received`, `tx_hashes`).

**Shapes.** An agent on a range venue takes a liquidity shape: `spot` (one
even range, the default), `curve` (heaviest at the price), `bid_ask`
(heaviest at the edges) or `spot_bid_ask` (half of each). On Uniswap v3 on
Arbitrum, Ethereum and Robinhood Chain, Uniswap v4 on Arbitrum and Ethereum,
PancakeSwap v3 and Infinity CL on BNB Chain and Aerodrome Slipstream on Base
a shape other than Spot opens as several ranges managed as one position:
`shape_ranges` is `auto` (chosen from live gas so opening and later closing
stays within 3% of the deposit) or 1 to 7. Elsewhere the agent keeps the
shape and opens one range. A one-sided range is one side at 0. Python:
`create_evm_agent(..., shape="curve", shape_ranges="auto")`,
`evm_open_cost(..., shape="curve", amount_usd=1000)`,
`copilot_evm_plan(text, shape="bid_ask", one_sided="below")`. Rust:
`NewAgent::shape`, `NewAgent::shape_ranges`, `OpenCostQuery`,
`copilot_evm_plan_shaped`. The terminal:

```
ponk open-cost arbitrum --dex uniswap_v3 --shape curve --amount-usd 1000
ponk create-evm-agent --name "weth usdc" --chain arbitrum --dex uniswap_v3 \
  --pool eip155:42161:0x... --down-pct 0.05 --up-pct 0.05 --shape curve --shape-ranges auto
ponk plan "$1000 in an arbitrum pool" --shape bid_ask --one-sided below
```

**One sentence to a fleet.** `copilot_evm_plan("$200 in the top 5 bnb pools")`
plans in dollars across one or more chains, and `copilot_evm_start(plan.id)`
creates one agent per pool and returns the `sign_urls`. The agents form a
copilot fleet, so `copilot_fleet`, `copilot_stop_fleet` and
`copilot_tighten_stop` act on them.

### Fees for an agent created with a key

An agent created through these clients, the CLI or any API key pays **a
one-time activation fee on its first open and a performance fee on the fees it
earns**, taken as fees are claimed, compounded or recentered. It pays the API
rate, which is not the rate of an agent created on ponk.exchange, and a wallet
holding $PONK pays less on both. A withdrawal or an exit from an agent that has
opened a position pays an exit fee on what leaves, taken in kind on every
chain; an agent that never opened a position pays none. The exact figures are
shown at the confirm step and returned by the API, never hardcode them:
`Agent.activation_fee_bps`, `Agent.managed_fee_bps` and `Agent.exit_fee_bps`
on a create, `evm_open_cost` before one, `fees` on a plan, and `exit_fees`
with `exit_fee_bps` on an EVM withdrawal or exit. Gas is
paid from the agent's own wallet.

$PONK holder tiers (0.21.0): 1,000,000 PONK takes 10% off every agent fee and
5,000,000 PONK takes 20% off; they do not stack, the higher one wins.
`ponk_perks(wallet)` (no key, CLI `ponk perks <wallet>`) returns the wallet's
`tier` (`none`, `1m`, `5m`), `next_tier` with the PONK still needed, every
tier, and each fee's rate per tier (`fee.tiers`, `fee.rate_for("5m")`).
A copilot plan's `totals` carry `ponk_tier` and the 5M rates beside the 1M
ones, and `exit_fee(agent_id)` states an LP agent's exit rate with the
owner's tier.

### Done on ponk.exchange

Three steps take your wallet in the browser and have no method here: signing
an agent's mandate, renewing it, and revoking it (which exits the position
first). `fund_link(agent_id)` opens the page for the first two. The P&L card
the app opens after every close is readable with a wallet session (0.21.0):
`agent_exit_card(agent_id)` for an agent's latest exit and
`position_close_card(signature)` for a position closed from your own wallet.

## Perpetuals agents on Hyperliquid

A Perpetuals agent is one typed trade: a market, a direction, isolated
leverage, the USDC it trades with and a stop that is always set. The server
builds the ticket from Hyperliquid's live prices (size, liquidation price,
stop price, loss at the stop) and refuses a trade its gates refuse, with one
sentence. Then the agent manages it: the stop rests on Hyperliquid, and
Liquidation Guard runs every tick, paused or not.

Leverage goes up to the market's own maximum on Hyperliquid. Two warnings need
the user to acknowledge them with typed text (`confirmation_text`,
`--confirm-name`): above 10x the sentence "I understand a gap can liquidate
me", which covers every warning of that trade; at 10x or less, for the
stop-room warning (the stop is inside the liquidation price but liquidation
is closer than twice the stop's distance), the agent's name. Break-even and
the trailing stop are on unless switched off (`break_even`, `trail`,
`trail_fraction`; CLI `--no-break-even`, `--no-trail`, `--trail-fraction`). Only the server knows the
stop-room warning, because it reads the live price, so the preview is the
authority: its `needs_confirmation` and `confirmation_warnings` say whether
it is needed and what it acknowledges. A stop at or past the
liquidation price is refused, with a sentence naming a stop that would work.
The user's stop is never loosened and Liquidation Guard never moves it. Once the trade is in profit the agent moves it to break-even and then trails it, only ever toward profit. Liquidation Guard judges the user's stop against the real liquidation price, places a stop of its own only when the user's would fire at or past liquidation (or none rests), and if it must re-place one it moves its own. With two stops resting, the one that fires first is the position's stop.

Preview first is how a client shows the user the warnings: never send a
confirmation the user has not been shown the preview's `confirmation_warnings`
for. It acknowledges only the warnings that ticket raised. Deleting a
Perpetuals agent is refused while its Hyperliquid account holds a position or
a balance: exit first.

Prices move. When an agent's decision feed says `perp_entry_needs_acknowledgement` ("Not opened yet: ..."), its trade now raises a warning (liquidation less than twice the stop away) that was not acknowledged when it was set up, and nothing opens until it is. Call `perp_acknowledge(agent_id)` (Rust `perp_acknowledge(id, None)`, CLI `ponk perpetuals acknowledge <id>`) with nothing typed: its `confirmation_warnings` are what to show the user, and they type the sentence when `high_leverage` is true, otherwise `name`; nothing changes. Then call it again with exactly what the user typed (`confirmation_text`, `--confirm-name`), never filled in for them. The agent then opens on its next check with the stop the user chose. `perp_agent(id).config.acknowledged` lists the kinds acknowledged (`high_leverage`, `stop_room`).

```python
from ponk import PonkClient

ponk = PonkClient(api_key="ponk_live_...")

# The board needs no key: mark, 24h change, volume, open interest, funding.
for m in ponk.perp_markets(limit=5).markets:
    print(m.coin, m.mark_px, m.funding_hourly)

# Check the ticket on live prices, creating nothing.
ticket = ponk.preview_perp_agent(coin="BTC", direction="long", leverage=3,
                                 capital_usd="500", stop_loss_pct="3")
print(ticket.ticket.sentence if ticket.ok else ticket.sentence)

# Create it. Nothing is signed or funded by this call.
agent = ponk.create_perp_agent(coin="BTC", direction="long", leverage=3,
                               capital_usd="500", stop_loss_pct="3")
print(agent.next)   # authorize it in the app, then fund its Hyperliquid account
```

```rust
use ponk::perpetuals::PerpTrade;

let trade = PerpTrade::new("BTC", "long", 3, "500", "3").take_profit_pct("10");
let agent = ponk.create_perp_agent(&trade).await?;
let now = ponk.perp_agent(agent.id.as_deref().unwrap_or_default()).await?;
```

```sh
ponk perpetuals markets --limit 10
ponk perpetuals preview --coin BTC --side long --leverage 3 --capital 500 --stop 3
ponk perpetuals create  --coin BTC --side long --leverage 3 --capital 500 --stop 3
ponk perpetuals say "tighten btc stop to 2%"
ponk perpetuals exit <id> --confirm
```

A key creates the agent and can preview, close, move the stop closer, pause,
resume and exit it, read its account, ledger, decision feed and closing card,
and plan and start a fleet from one sentence (`copilot_perp_plan`,
`copilot_perp_start`). Authorizing the agent (which proves the address
withdrawals go to) is a wallet signature in the app and has no method here.
An exit always withdraws to that proven address, or as USDC to the owner's
Solana wallet when the authorization names a Solana payout. `practice=True`
runs the same trade on live mainnet prices with a practice balance and sends
nothing. `network` on every answer names the Hyperliquid network the agent
trades on. A close, a stop move or an exit wakes the agent to act at once
rather than at its next scheduled check.

**Funding from a Solana wallet (0.21.0).** Where `perp_agent(id).sol_funding`
is set, a live mainnet agent can be funded with SOL or USDC from the owner's
Solana wallet, arriving as USDC on its Hyperliquid account through Relay.
These routes take a WALLET SESSION, never an API key, because the deposit is
the owner's own signature: `perp_sol_fund_prepare(id, asset="SOL",
amount="2.5")` returns one unsigned, already simulated transaction with what
arrives, the least that may and Relay's fee; the wallet signs it without
sending, and `perp_sol_fund_submit(id, funding_id=..., signed_transaction=...)`
sends it once. `perp_sol_fundings(id)` lists every deposit and its status
(an `unknown` one is read again, never resent). Withdrawals paid to the
Solana wallet are in `perp_sol_payouts(id)` and on each ledger withdrawal as
`solana_payout`, delivered once the USDC is minted. CLI: `ponk perpetuals fundings <id>` and `payouts <id>` with
`PONK_SESSION`.

**Custom rules (0.21.0, switched off for accounts).** A Perpetuals agent can
run a rule set (`if` all or any of 1 to 6 conditions on the mark, moves,
funding, volatility, unrealized P&L, ROE, the position and the clock, `then`
open, add, reduce, close, tighten the stop or pause), with a cooldown and a
daily action budget, every action through the signed mandate, the risk
checks and Liquidation Guard. `perp_agent_rules`, `set_perp_agent_rules`,
`validate_custom_rules`, `rules=` on create and preview (where `direction`
may then be `both`), and Jupiter order rules (`order_rules`,
`create_order_rule`, `update_order_rule`, `delete_order_rule`), which prepare
orders and send the owner a link to sign, never placing one. These routes
answer 404 until Ponk switches custom rules on.

### The hedged LP agent (not enabled for accounts yet)

An LP agent with a linked Perpetuals agent that shorts its volatile token on
Hyperliquid. It is built and switched off: `hedge_preview`, `hedge`,
`set_hedge` and `hedge_off` (`/v1/agents/hedge/preview`,
`/v1/agents/{id}/hedge`) answer 404 until Ponk turns it on. The methods are
here so code written against them works the day it is.


**They never compute a number the server did not send.** Every USD field
crosses the wire as a string or null, and null means *could not be priced*, not
*zero*. A client that helpfully substituted `0.0` there would turn "we do not
know what this is worth" into "this is worth nothing", and those are opposite
statements to someone deciding whether to withdraw. So the types keep the null
and it is the caller's job to render a dash.

**They never sign, never broadcast, and never hold a private key.** An API key
authorises calls to ponk; it does not authorise a transaction. Actions that
move funds are executed by the agent's own wallet under a scoped, expiring
mandate you granted in the app, and the clients cannot create or widen one.

**They are thin on purpose.** One method per endpoint, no code generation, no
retry-and-hope loop hiding a failure. Errors arrive as distinct types
(`PonkAuthError`, `PonkRateLimitedError`, `PonkConflictError`, and so on)
because "the key is wrong" and "you are going too fast" call for different
handling, and collapsing them into one exception is how a caller ends up
retrying an authentication failure forever.

## What you can drive

| | |
|---|---|
| **Read** | `whoami` · `list_agents` · `get_agent` · `agent_performance` · `agent_position` · `agent_value_history` · `agent_decisions` · `agent_wallet` · `agent_mandate` · `list_positions` · `list_logs` · `get_public_link` · `list_follows` · `points` · `points_leaderboard` · `referral` · `creator_dashboard` · `check_handle` |
| **Act** (`trade` scope) | `create_agent` · `copy_agent` (Python) · `optimize_draft` · `pause_agent` · `resume_agent` · `set_dry_run` · `set_mode` · `update_config` · `update_exits` · `set_auto_compound` · `set_autonomous` · `share_agent` · `unshare_agent` · `follow` · `unfollow` · `claim_handle` · `compound` · `withdraw` · `exit_agent` · `rebalance` · `collect_fees` · `rename_agent` · `delete_agent` · `create_agent_wallet` · `custody_withdraw` · `custody_exit` |
| **EVM chains** (0.15.0) | `evm_chains` · `evm_pools` · `evm_pool` · `evm_token` · `evm_open_cost` · `create_evm_agent` · `set_stake_rewards` · `copilot_evm_plan` · `copilot_evm_get_plan` · `copilot_evm_start` · `evm_fleet` · helpers `pool_id` · `v4_pool_id` · `token_id` · `parse_evm_id` · `wei_to_native` · `fund_link` · `fund_links`. Every agent read and control above works on an EVM agent by id. |
| **All chains** (0.16.0) | `chains` on `leaderboard` · `calls_feed` · `top_calls` · `callers_board` · `x_feed` · `x_trending` · `x_callers` · `wallets_feed` · `wallet_activity` (Rust: the `_on` methods, `CallsFeedQuery`, `XFeedQuery.chains`, `WalletFeedQuery.chains`) · `feed_prefs` · `set_feed_prefs` · `weekly_recap` (Rust: `weekly_recap_typed`) · EVM token ids on `x_token` · `call_preview` · `post_call` · EVM shapes on `create_evm_agent` · `evm_open_cost` · `copilot_evm_plan` |
| **0.21.0** | $PONK tiers on `ponk_perks` (`tier`, `next_tier`, `tiers`, each fee's `tiers`) · `exit_fee` · `agent_exit_card` · `position_close_card` · Perpetuals funding from Solana: `perp_sol_fund_prepare` · `perp_sol_fund_submit` · `perp_sol_fundings` · `perp_sol_payouts` (wallet session) · `solana_payout` on ledger withdrawals · custom rules, switched off for accounts: `perp_agent_rules` · `set_perp_agent_rules` · `validate_custom_rules` · `order_rules` · `create_order_rule` · `update_order_rule` · `delete_order_rule` · hedged LP agent, switched off for accounts: `hedge_preview` · `hedge` · `set_hedge` · `hedge_off` |
| **0.22.0, Ponkfolio** | No key, and the key is never sent: `wallet_networks` · `wallet_portfolio` (Solana, Bitcoin and the EVM networks, up to 40 `chain:address` entries) · `swap_quote` (same-chain or cross-chain) · `prepare_swap` (unsigned: your own wallet signs and sends) · `swap_status`. API key: `payments_agent` · `pay` (needs `confirm`) · `list_payments` · `get_payment`. Webhook kinds `payment_approval` · `payment_paid` · `payment_refused` |
| **Fleet** | `create_agents` · `fund_prepare` · `fleet` · `iter_fleet` / `fleet_all` · `get_batch` · `exit_agents` · `withdraw_agents` · `claim_agents` (Rust: `claim_agents` / `claim_all_agents`) |
| **0.17.0** | `claim_agents` (collect all, to your wallet by default) · `agent_positions` (one position shape on every chain) · `agent_action` (claim, compound or rebalance on one route) · `registry` (what every venue can do, no key) · `wallet_history` (any wallet's LP value line, no key) · farming rewards on Solana agents' `agent_performance` · PancakeSwap Infinity Bin |
| **Swap orders** | `plan_orders` (one sign link) · `orders_challenge` · `orders_verify` · `orders_refresh` · `orders_logout` · `order_mint_support` · `craft_order_deposit` · `create_price_order` · `create_dca_order` · `cancel_order` · `confirm_order_cancel` · `list_orders` · `cancel_orders` · `confirm_order_cancels` |
| **Copy and follow** | `copy_source` · `follow_status` · `follow_leader` · `update_follow` · `unfollow_leader` · `answer_follow_offer` · `list_copy_follows` · `follow_leaders` · `follow_many` · `wallet_follow` · `unfollow_wallet` · `answer_wallet_offer` · `copy_log` · `copy_referral` · `attach_copy_referral` |
| **Self-custody** (unsigned) | `agent_rebalance_prepare` · `agent_rebalance_prepare_split` · `agent_rebalance_prepare_open` · `agent_rebalance_mark` · `agent_fees_prepare` · `agent_fees_mark` · `agent_fees_confirm` · `position_open_prepare` · `position_mark_tx` · `position_rebalance_split` · `position_rebalance_open` · `position_rebalance_tick` · `position_compound_prepare` · `position_claim_prepare` · `lp_withdraw_prepare` · `reclaim_wsol_prepare` · `stranded_positions` · `cleanup_position_prepare` · `positions_sync` · `clouds_referral_claim_prepare` |
| **Account** (0.7.0) | calls · push · `pnl_card` / `referral_card` looks · `set_referral_code` · `add_referral_code` · `apply_creator` · leaderboard privacy · `clear_logs` · `weekly_recap` · `my_ponkillionaires` · `telegram_status` · `share_position_telegram` · `rank_presets` |
| **Account** | `portfolio` · `portfolio_history` · `list_transactions` · `list_risk_events` · `list_fees` · `fee_summary` · `agent_proof` · `agent_range_history` · notifications · recommendations · `notify_settings` · presets |
| **Public** (no key) | `health` · `pool` · `range_cost` · `ponk_perks` · `leaderboard` · `public_agent` · `public_agent_value_history` · `public_points_leaderboard` · `resolve_referral` · `agents_activity` · `ponkillionaires_week` |
| **X Tracker** (no key) | `x_feed` · `x_trending` · `x_callers` · `x_token` · `x_accounts` · `x_status` |
| **Wallet Tracker** (no key) | `wallets_feed` · `wallets_defaults` · `wallets_status` · `wallet_activity` |

`create_agent` accepts `dry_run=True`, which runs the whole decision loop and
records what it *would* have done without sending a transaction. Start there.
Say so explicitly: on `POST /v1/agents` an omitted `dry_run` creates a LIVE
agent, the opposite of the app's default, and the Python client requires the
argument for that reason.

`set_autonomous` switches autonomous signing on under a mandate you already
signed in the app, or off. It cannot create a mandate. `agent_mandate` reads
that mandate's expiry, which is the thing to watch: a lapsed mandate stops the
agent signing without any error.

`referral()` carries your referral share: `share_bps`, your share of ponk's
platform fee on the agent yield of the people you referred, plus a share of the
activation fee on each of their agents' first open, both paid inside the fee
transaction itself and never added to what they pay.

## Run a fleet

Open ten agents, fund them with one signature, close them all:

```python
batch = ponk.create_agents([dict(body, name="fleet %d" % i, dry_run=True) for i in range(10)])
ids = [it.agent_id for it in batch.items if it.ok]

plan = ponk.fund_prepare(ids)     # UNSIGNED transfers, ten in one transaction
print(plan.sign_urls)             # your wallet signs on ponk.exchange

for row in ponk.iter_fleet():     # wallet balance, mandate expiry, value
    print(row.agent.name, row.wallet and row.wallet.lamports)

got = ponk.claim_agents(ids)      # collect every agent's fees to your wallet
out = ponk.exit_agents(ids)       # close every position, sweep every wallet home
while out.running:
    out = ponk.get_batch(out.batch_id)
```

`fund_prepare` names agent ids, never addresses: the server resolves each
agent's own wallet. Neither the SDK nor the server signs; the transfers come
back unsigned for your wallet, on ponk.exchange or in wallet software you
control. The full script is
[`python/examples/fleet.py`](python/examples/fleet.py).

## Watch the market without a key

```python
from ponk import PonkClient

ponk = PonkClient()
for t in ponk.x_trending(window="1h").tokens:
    print(t.symbol, t.accounts_1h, "accounts, first call by", t.first_call.screen_name, t.multiple or "-")

for e in ponk.agents_activity().events:
    print(e.kind, e.dex, e.at, e.usd or "-")

week = ponk.ponkillionaires_week()
for s in week.standings[:3]:
    print(s.rank, s.display_name or s.owner_key, s.pnl_usd)

activity = ponk.wallet_activity(ANY_WALLET_ADDRESS)
print(activity.mode, [(e.kind, e.usd) for e in activity.items[:5]])
```

Following X accounts and tracking your own wallets are app session routes
(`/me/x/*`, `/me/wallets/*`). They take a wallet sign-in, not an API key, so
they are not in these clients. Live copy follow, Copy LP and the card and push
settings are, from 0.7.0.

## Chains on the boards and trackers

The agents leaderboard, Calls, the X Tracker and the Wallet Tracker cover
Solana, BNB Chain, Base, Ethereum, Arbitrum, Robinhood Chain and Elysium. Each read
takes `chains` (a list of chain ids, or `all`) and every answer says which
chains it covers. A token is a Solana mint or an EVM token id
(`eip155:<chain id>:0x...`), a wallet a Solana or an EVM address. A signed-in
read that names no chains uses the account's saved filter.

```python
import os
from ponk import PonkClient, evm

ponk = PonkClient(api_key=os.environ["PONK_API_KEY"])
board = ponk.leaderboard("7d", chains=["bsc"])      # ranks from 1 on BNB Chain
cake = evm.token_id("bsc", "0x0E09FaBB73Bd3Ade0a17ECC321fD13a19e81cE82")
print(ponk.x_token(cake).price_source)
ponk.set_feed_prefs("all")
```

```rust
let board = ponk.leaderboard_on(Some("7d"), Some(&["bsc"])).await?;
let cake = ponk::evm::token_id("bsc", "0x0E09FaBB73Bd3Ade0a17ECC321fD13a19e81cE82")?;
let token = ponk.x_token(&cake).await?;
ponk.set_feed_prefs(&ponk::FeedChains::All).await?;
```

```
ponk leaderboard --window 7d --chains bsc
ponk feed-prefs set all
```

## Copy a Top Ponkillionaire

Every agent its owner chose to share is on the public leaderboard, ranked
against holding its opening tokens, and every row carries a `copy` block: the
venue, pool, strategy and config, with nothing of the owner's in it. Copying is
a read and a create on your own wallet; the leaderboard needs no key.

```python
board = ponk.leaderboard(window="7d")
best = board.ranked[0]
print(best.slug, best.vs_hodl_pct, best.pnl_usd or "-")

agent = ponk.copy_agent(best, name="copied " + best.slug,
                        wallet_address=me.wallet_address, dry_run=True)
ponk.follow(best.slug)        # told when it opens, rebalances or exits
ponk.share_agent(agent.id)    # put yours on the board too
```

```rust
let board = ponk.leaderboard(Some("7d")).await?;
let best = &board.ranked[0];
let body = best.copy.to_new_agent("copied", &wallet).expect("copyable");
let agent = ponk.create_agent(&body).await?;
ponk.follow(best.slug.as_deref().unwrap_or_default()).await?;
```

Points (Season 1) and referrals are readable with the same key:
`points()`, `points_leaderboard()`, `referral()` (earned, owed and unproven,
never summed) and, once you claim a handle with `claim_handle`, the Creator
dashboard at `creator_dashboard()`.

## Place orders: one link, your wallet signs

Limit, trailing, take-profit and stop-loss orders and DCA run on Jupiter's
Trigger and Recurring programs from your own wallet's Jupiter vault. The SDK
cannot sign a deposit, so it validates the orders and hands back one link:

```python
from ponk import limit_order, dca_order, tp_sl_order

SOL, USDC = "So11111111111111111111111111111111111111112", "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
plan = ponk.plan_orders([
    limit_order(USDC, SOL, 50_000_000, target_usd=140.0),              # buy SOL at 140
    limit_order(SOL, USDC, 1_000_000_000, trailing_bps=500),           # trail 5% under the high
    dca_order(USDC, SOL, 20_000_000, 10, 86_400, band_trigger_mint=SOL, max_price_usd=180.0),
])
print(plan.sign_url)   # open it with your wallet: one sign-in, one deposit per order
```

`plan_orders(cancel=[{"family": "price", "id": ...}])` or `cancel_all=True`
puts cancels on the same page. Ponk adds no fee to orders.

## Orders from a program that holds its own key

The self-sign steps take your signer as a callback, so the key never leaves
your code:

```python
session = ponk.orders_sign_in(lambda text: my_wallet.sign_message_b58(text))
token = session.access_token          # about 15 minutes; orders_refresh renews it

made = ponk.place_order(token, "price", {
    "orderType": "single", "inputMint": USDC, "outputMint": SOL, "inputAmount": "50000000",
    "triggerMint": SOL, "triggerCondition": "below", "triggerPriceUsd": 140.0,
    "slippageBps": 100, "expiresAt": expires_at_ms,
}, sign_transaction=lambda b64: my_wallet.sign_tx_b64(b64))

batch = ponk.cancel_orders(token, all_orders=True)          # UNSIGNED withdrawals
ponk.confirm_order_cancels(token, [
    {"family": it.family, "id": it.id, "cancelRequestId": it.cancel().request_id,
     "signedTransaction": my_wallet.sign_tx_b64(it.cancel().transaction)}
    for it in batch.items if it.ok
])
```

A 504 `outcome_unknown` on a create or confirm means it may have landed: read
`list_orders(token, state="active")` before anything else.

## Follow people

```python
ponk.follow_person("kader")
for row in ponk.following_feed().rows:
    print(row.actor.name, row.verb, row.pool, row.copy.mode)
for hit in ponk.people_search("@ka").people:   # by handle, /r/ code or name, no key
    print(hit.display_name, "@" + (hit.handle or ""), hit.followers)
for r in ponk.recommended_people().people:    # who to follow, with why
    print(r.name, r.reason)
```

## Copy and follow live

```python
agent = ponk.copy_agent(best, name="copied", wallet_address=me.wallet_address, dry_run=True)
ponk.copy_source(agent.id, best.slug, follow=True)   # the row's board key: its slug
print(ponk.follow_status(agent.id).mirrored_keys)

# Copy LP: mirror a wallet's LP moves at 25% of its size, at most $200 a move, ask first
ponk.wallet_follow(agent.id, leader=LEADER_WALLET, size_pct=25, max_usd_per_action=200, auto_mirror=False)
for e in ponk.copy_log(agent.id).entries:
    print(e.outcome, e.reason)
```

## Stream social activity live

`live_feed()` is a snapshot; `stream_social()` is the same activity pushed as
it happens, over Server-Sent Events (the API has no WebSocket). It is a
long-lived generator with no key for the public stream:

```python
for event in ponk.stream_social():            # public=False streams your following graph, needs a key
    if event.event == "resync":               # reload from live_feed() to fill the gap
        continue
    print(event.event, event.data)            # "ready" once, then a "row" per event
```

The Python client reads the event stream with the standard library, so it
stays dependency-free. Reconnection is yours: wrap the loop and call again to
resume. `examples/stream.py` is the whole thing.

## Run a self-custody agent from code

A self-custody agent never holds a key of ours: it raises recommendations and
you sign each move. The loop is prepare, sign, send, mark:

```python
for rec in ponk.list_recommendations(status="pending"):
    p = ponk.agent_rebalance_prepare_split(rec.agent_id, new_lower_bin_id=lo, new_upper_bin_id=hi,
                                           strategy="spot_balanced", max_slippage_bps=100)
    close_sig = my_wallet.sign_and_send(p.unsigned_tx_b64)
    o = ponk.agent_rebalance_prepare_open(rec.agent_id, {"close_signature": close_sig,
        "new_lower_bin_id": lo, "new_upper_bin_id": hi, "strategy": "spot_balanced",
        "max_slippage_bps": 100, "fee_event_ids": p.fee_event_ids})
    open_sig = my_wallet.sign_and_send(o.open_tx_b64)
    ponk.agent_rebalance_mark(rec.agent_id, signature=open_sig,
                              new_position_address=o.new_position_address, close_signature=close_sig)
```

## Rank every preset in one call

```python
rank = ponk.rank_presets("meteora_dlmm", POOL, window_days=7)
for row in rank.rows[:3]:
    print(row)
```

The same Plot engine and preset set the site uses, with your saved models
included. Six ranks a minute per account; a repeat is cached.

## Ranges are the whole game

Concentrated liquidity earns fees only while the price is inside your range.
Too tight and you are out of range earning nothing; too wide and your capital
is spread so thin the fees do not cover divergence. The entire job is choosing
a range, knowing when it stopped being right, and moving it only when moving it
is worth more than it costs.

That last clause is where most automation goes wrong, because a rebalance is
not free: gas, a balancing swap, rent, and a performance fee. An agent that
rebalances on every wobble loses to one that holds. `list_logs` returns the
declines as well as the actions, which is the half most automation never shows
you.

## Security

The API these clients call was assessed by **zauth (Vector)** on 29 September
2026, alongside the web application and the MCP server: a deep scan over 51
endpoints and 58 input vectors, 389 turns. **12 findings: 3 high, 5 medium,
1 low, 3 informational. No critical.**

All 12 findings were remediated on 30 September 2026, each verified against the
live site rather than from the diff. Eight are closed; the missing
Content-Security-Policy is partially fixed, since the policy ships report-only
with a violation collector and so does not block yet.

- [Report (PDF)](https://ponk.exchange/audits/zauth-ponk-exchange-2026-09-29.pdf)
- [Audits](https://ponk.exchange/docs/audits), with the per-finding remediation table

To report something, see
[SECURITY.md](https://github.com/ponkexchange/ponkexchange/blob/main/SECURITY.md).

## Versioning

Changes per release are in [CHANGELOG.md](CHANGELOG.md).

Each client carries its own version (`python/ponk/_version.py`,
`rust/Cargo.toml`) and tracks the deployed API. The API is versioned at
`/v1`; a breaking change there gets a new path, not a silent redefinition of an
existing field.

## License

Apache-2.0. See [LICENSE](LICENSE).
