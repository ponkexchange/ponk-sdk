# Changelog

Both clients carry the same version from 0.4.0 on. Python lives in
`python/ponk/_version.py`, Rust in `rust/Cargo.toml`.

## 0.22.0

The Ponkfolio wallet and its Payments agent, in both clients and the CLI.

- **Wallet data plane, no key.** These routes are public and the clients
  never send the API key on them (`/dex/...`, `{"data": ...}` unwrapped):
  `wallet_networks` (`GET /dex/networks`: every network the wallet holds,
  its chain id, gas coin, and whether balances, swaps and bridges work
  there), `wallet_portfolio` (`GET /dex/portfolio?wallets=`: up to 40
  `chain:address` entries across Solana, Bitcoin and the EVM networks,
  priced in USD, with a per-chain status), `swap_quote` (`GET /dex/quote`:
  same-chain through Ponk's router, cross-chain through LI.FI with
  `to_chain`), `prepare_swap` (`POST /dex/swap/prepare`: the unsigned
  transaction, EVM steps or PSBT for the caller's own wallet; the SDK never
  signs or broadcasts) and `swap_status` (`GET /dex/swap/status`: a LI.FI
  swap's state). Models `WalletNetwork`, `WalletToken`, `WalletBalance`,
  `WalletChainStatus`, `WalletPortfolio`, `SwapQuote`, `SwapRoute`,
  `SwapHop`, `SwapNetworkFee`, `SwapPlatformFee`, `SwapLifiRoute`,
  `SwapLifiFee`, `PreparedSwap`, `SwapEvmStep`, `SwapSimulation`,
  `SwapTracking`, `SwapStatus`, `SwapLeg`. Rust request types
  `SwapQuoteRequest`, `PrepareSwapRequest`.
- **A null is not a zero.** `WalletPortfolio.total_usd` and a balance's
  `usd_value` stay `None` when the server could not price them;
  `unconfirmed_sats` on a Bitcoin row is a signed string, as sent.
- **Payments agent (API key).** `payments_agent` (`GET /v1/pay/agent`,
  `None` when the account has none), `pay` (`POST /v1/pay`: an x402 URL, or
  an address with a USDC amount; the chain is read from the address when left
  out), `list_payments(status, limit)` (`GET /v1/pay/requests`) and
  `get_payment(id)` (`GET /v1/pay/requests/{id}`). `pay` sends real USDC at
  once inside the limits the owner signed, so it requires `confirm=True`
  (Rust: `confirm: true`); without it the client refuses and sends nothing.
  A malformed request is refused client-side the same way. Over the limits a
  payment waits for the owner's approval in the Ponkfolio app
  (`needs_approval()`); an `unknown` outcome is read before anything is
  retried. Approving, declining, limits and withdrawals stay in the app.
  Models `PayAgent`, `PayWallets`, `PayBalances`, `PayLimits`, `PayPayee`,
  `PayResult`, `PayResponse`, `Payment`, `PayNetworkFee` (Rust adds
  `PaySolBalances`, `PayBaseBalances`, `PayWithdrawal`, `PayRequest`).
- **Webhooks.** `EVENT_KINDS` lists `payment_approval`, `payment_paid` and
  `payment_refused`.
- **Errors.** The error envelope's `details` is kept: Python
  `PonkAPIError.details`, Rust `ApiError::details()`. A swap refused by
  its risk checks (422 `risk_rejected`) carries its checks and simulation
  there, a moved price (409 `price_moved`) the new minimum.
- **CLI.** `ponk networks`, `ponk wallet <chain:address>...` (the agent form
  `ponk wallet <id>` is unchanged; the two cannot be mixed), `ponk
  swap-quote`, `ponk swap-status`, `ponk pay-agent`, `ponk payments
  [--status] [--limit]`, `ponk payment <id>` and `ponk pay ... --confirm`.

## 0.21.0

Parity with the live API, in both clients and the CLI.

- **$PONK holder tiers.** 1,000,000 PONK takes 10% off every agent fee and
  5,000,000 PONK takes 20% off; they do not stack, the higher one wins.
  `ponk_perks` reads `tier` (`none`, `1m`, `5m`), `next_tier` (the tier above
  with `shortfall_ui`, `None` at the top) and `tiers`, and every fee carries
  `tiers` (what each tier pays) with `rate_for("1m" | "5m")`. New models
  `PonkTierRate`, `PonkTierInfo`, `PonkNextTier`. CLI `ponk perks <wallet>`.
  A copilot plan's `totals` document `ponk_tier` and the 5M rates
  (`ponk_fee_holder_5m_bps`, `activation_fee_holder_5m_bps`,
  `exit_fee_holder_5m_bps`). `exit_fee(agent_id)` (wallet session) states an
  LP agent's exit rate with the owner's `ponk_tier`.
- **Fixed, Python:** the published holder constants were stale.
  `ACTIVATION_FEE_HOLDER_BPS` is 90 (was 50), `ACTIVATION_FEE_API_HOLDER_BPS`
  135 (was 75), `EXIT_FEE_HOLDER_BPS` 90 (was 50), matching the fee model.
  New: `ACTIVATION_FEE_HOLDER_5M_BPS` (80), `ACTIVATION_FEE_API_HOLDER_5M_BPS`
  (120), `EXIT_FEE_HOLDER_5M_BPS` (80), `FARM_REWARD_FEE_HOLDER_5M_BPS`
  (800), `PONK_TIERS`, `PONK_TIER_THRESHOLDS`, `PONK_TIER_DISCOUNT_PERCENT`.
  The live rates are still the perks read's.
- **Perpetuals funding from a Solana wallet.** `perp_sol_fund_prepare`
  (`POST /perp-agents/{id}/fund/solana/prepare`: one unsigned, simulated
  transaction, what arrives, the least that may, Relay's fee, the Solana
  fee), `perp_sol_fund_submit` (sends the owner's signed transaction once)
  and `perp_sol_fundings` (every deposit, its status and links). WALLET
  SESSION routes: Python sends `session_token` only and never the API key
  there; Rust takes the session as the first argument.
- **Solana payouts.** `perp_sol_payouts` (`GET
  /perp-agents/{id}/payouts/solana`), and `solana_payout` on each ledger
  withdrawal (`PerpSolPayout`: `sent`, `burned`, `attested`, `delivered`,
  `minted_usd`, `mint_tx`, `outcome_unknown`). Wallet session. CLI
  `ponk perpetuals fundings <id>` and `payouts <id>` with `PONK_SESSION`.
- **The cards after a close.** `agent_exit_card` (`GET
  /agents/{id}/exit-card`, an `ExitSnapshot`) and `position_close_card`
  (`GET /positions/close-card/{signature}`, `PositionCloseCard`), wallet
  session.
- **Custom rules, switched off for accounts.** `perp_agent_rules`,
  `set_perp_agent_rules`, `validate_custom_rules`, `rules` on Perpetuals
  create and preview (with rules `direction` may be `both`; Python
  `rules=`, Rust `PerpTrade::rules`, CLI `--rules FILE` and `--side both`),
  `rules` on the agent's config, `rule_warnings` on the preview and the
  create, and Jupiter order rules (`order_rules`, `create_order_rule`,
  `update_order_rule`, `delete_order_rule`). CLI `ponk perpetuals rules` and
  `set-rules`. These routes answer 404 until Ponk switches custom rules on.
- **The hedged LP agent, not enabled for accounts yet.** `hedge_preview`,
  `hedge`, `set_hedge` and `hedge_off` (`/v1/agents/hedge/preview`,
  `/v1/agents/{id}/hedge`). Every hedge route answers 404 until Ponk turns it
  on. Rust `HedgePreviewRequest` and `HedgeSettings` are the bodies.
- **Instant owner actions.** A close, a stop move or an exit wakes the
  Perpetuals agent to act at once rather than at its next scheduled check;
  the docstrings say so.
- **Fee legs.** A Ponk fee Hyperliquid would refuse is never sent: it stays
  `pending` until it can go and never holds up a withdrawal or an entry.
  The refusal detail the server stores is not served by the API, so the
  clients carry no field for it.
- **Rust, breaking for struct literals:** `PerpTrade` gains `rules`,
  `FeeRates` gains `tiers`, `PonkPerks` gains `tier`, `next_tier`, `tiers`,
  `PerpWithdrawal` gains `solana_payout`. Build a `PerpTrade` with
  `PerpTrade::new` and the read models with `..Default::default()`.

## 0.20.0

Perpetuals parity with the live API, in both clients and the CLI.

- **The sentence above 10x.** A trade above 10x is acknowledged with the
  sentence "I understand a gap can liquidate me", typed by the user
  (`HIGH_LEVERAGE_ACK_PHRASE`); at 10x or less a stop with little room before
  liquidation is still acknowledged with the agent's name.
  `perpetuals.confirmation_ask` says which, and the acknowledge answer
  carries `high_leverage`. Every docstring, README and CLI hint says so.
- **Break-even and the trailing stop.** `break_even`, `trail` and
  `trail_fraction` (0.002 to 0.5) on create and preview (Rust
  `PerpTrade::break_even`, `trail`, `trail_fraction`; CLI `--no-break-even`,
  `--no-trail`, `--trail-fraction`). The preview answers them with
  `break_even_at_px` and `trail_starts_at_px`; the agent's config carries
  them.
- **The order book and agents' real trades, no key.** `perp_order_book`
  (`GET /public/perp/markets/{id}/book`, `sig_figs` 2 to 5) and
  `perp_results` (`GET /public/perp/results`, `market`, `limit` 1 to 100);
  CLI `ponk perpetuals book` and `ponk perpetuals results`.
- **Funding from Solana and the Solana payout.** `perp_agent(id).sol_funding`
  states the limits where it is switched on; an exit's `solana_payout` names
  the Solana wallet a Solana-payout agent pays. The deposit itself is signed
  in the app.
- **Delete.** `delete_agent` documents the Perpetuals rule: refused while the
  agent's Hyperliquid account holds a position or $0.01 or more, a withdrawal
  is on its way, or the account cannot be read; a practice agent always
  deletes.

## 0.19.0

Elysium: LP agents on Kinetiq's L2 that settles to HyperEVM (chain id 99901, gas and funding in HYPE), on Uniswap v2, v3 and v4.

- `elysium` is a chain everywhere a chain is taken: `CHAINS`, `EVM_CHAIN_IDS`, `NATIVE_SYMBOL` (HYPE), the Uniswap venues' chain lists, and the shape venues (several ranges as one position on Uniswap v3 and v4).
- Pools, open cost, agents, feeds and the leaderboard accept and return `elysium` (Python and Rust clients, and the CLI's `--chain`).
- Ponk moves no funds onto Elysium: fund an agent with HYPE bridged from HyperEVM with Kinetiq's bridge. Withdrawing back to HyperEVM waits out the rollup challenge period, about 5.5 days.

## 0.18.0

Both clients and the `ponk-cli` crate. Perpetuals agents on Hyperliquid.

- **Markets, no key.** `perp_markets` (`GET /public/perp/markets`, `q`,
  `sort`, `limit`), `perp_market`, `perp_candles`, `perp_funding_history`,
  any 0x wallet's account and positions (`perp_wallet`) and 30 day PnL
  (`perp_wallet_pnl`), the curated long and short book (`perp_book`) and the
  one sentence parser (`perp_parse`).
- **Agents.** `perp_agents`, `perp_agent` (the trade, the account and
  position, the newest decision, realized net against the high-water mark,
  any exit), `perp_agent_balances`, `perp_agent_ledger` (orders, fills,
  funding, fee transfers, withdrawals), `perp_agent_decisions` and
  `perp_agent_exit_card`.
- **Typed trades.** `preview_perp_agent` (every gate, creating nothing) and
  `create_perp_agent`; Rust takes a `perpetuals::PerpTrade`. Leverage goes up
  to the market's own maximum on Hyperliquid; the clients check only that it
  is a whole number, 1 or more, and the server keeps every other gate.
  **Above 10x the high leverage warning is acknowledged, never refused:**
  `perpetuals.HIGH_LEVERAGE_WARNING` ("Above 10x a sudden 4% price jump can
  pass the liquidation price before any stop fills.", also `ponk.HIGH_LEVERAGE_WARNING`
  in Python), `perpetuals.HIGH_LEVERAGE_ABOVE` (10) and
  `perpetuals.needs_confirmation(leverage)`; the agent's name, typed by the
  user after the warning, goes in `confirmation_text` (Python keyword, Rust
  `PerpTrade::confirmation_text`, sent as `confirmationText`). Without it the
  server answers 422 with the warning and the name to type.
- **Warnings.** `PerpPreview.warnings` and `PerpCreated.warnings` (and
  `PerpSaid` in Python): what the confirm step warns about, never a refusal
  (a crowded side, a thin market, unknown funding or volume, above 10x, a
  liquidation price inside three days of the market's normal daily range,
  a stop with little room before liquidation). Empty from a server that
  sends none. `PerpPreview.needs_confirmation` is true above 10x or with the
  stop-room warning (below).
- **Owner actions.** `perp_say` (one sentence: open, close, tighten),
  `close_perp_agent` and `exit_perp_agent` (both need confirm, refused
  before sending without it), `tighten_perp_stop` (closer only). An open
  above 10x through `perp_say` answers the warning first; the same sentence
  with the agent's name typed by the user acknowledges it (Python
  `perp_say(text, confirmation_text="BTC")`, Rust `perp_say_confirmed`, sent
  as `confirmationText`). `confirm` is for a close and never acknowledges
  the warning.
  `pause_agent` and `resume_agent` work on a Perpetuals agent.
- **Fleets.** `copilot_perp_plan`, `copilot_perp_get_plan`,
  `copilot_perp_start` (Python `confirmations={leg_index: typed_name}`, Rust
  `copilot_perp_start_confirmed(plan_id, &confirmations)`, one per leg above
  10x); `copilot_tighten_agent_stops` (every agent's own stop, each agent's
  sentence in `answers`: read from the `answers` key, or from the older
  `agents` list, `answers` first), `copilot_pause_fleet` and
  `copilot_resume_fleet`.
  `CopilotFleetSummary.kind`, `CopilotFleet.kind` and `CopilotFleet.perp`
  (every agent's side, leverage, value, PnL, margin usage, liquidation
  distance and close state, with the totals).
- **CLI.** `ponk perpetuals` (`markets`, `agents`, `agent`, `decisions`,
  `ledger`, `card`, `preview`, `create`, `say`, `close`, `stop`, `exit`,
  `plan`, `start-plan`, `fleet-stop`, `fleet-pause`, `fleet-resume`).
  `create --confirm-name NAME`, `say --confirm-name NAME` and `start-plan
  --confirm-name INDEX=NAME` (the leg's name, like `0="BTC Long 20x"`)
  acknowledge the warning above 10x; `create` without it prints the warning
  and the flag and sends nothing. `preview`, `create`, `say` and `plan` print
  the warnings before the result.
- **The stop rule and one acknowledgement.** A stop at or past the padded
  liquidation price is still refused, and the sentence now names a stop that
  would work. A stop inside liquidation but with liquidation closer than
  twice the stop's distance is no longer a refusal: it is the stop-room
  warning, which, like leverage above 10x, needs the agent's name typed by
  the user. ONE typed name (`confirmation_text`, `--confirm-name`)
  acknowledges every warning that needs it. The user's stop is never
  loosened and Liquidation Guard never moves it; once the trade is in
  profit the agent moves it to break-even and then trails it, only ever
  toward profit. The server compares the name exactly after trimming,
  except the market ticker, in any case (`btc` matches `BTC`).
  - Only the server knows the stop-room warning, so the preview is the
    authority. `PerpPreview.needs_confirmation` is true above 10x OR with the
    stop-room warning, and the new `PerpPreview.confirmation_warnings` is
    what the typed name acknowledges (`warnings` still lists every warning).
    `perpetuals.needs_confirmation` keeps taking a leverage (the above-10x
    half only) and now also takes a preview, a plan leg or a ticket (Python:
    the models or the same answers as dicts; Rust: `&PerpPreview`,
    `&PerpPlanLeg`, `&PerpTicket` through the `perpetuals::NeedsConfirmation`
    trait) and returns the server's own flag.
  - The ticket (`PerpPreview.ticket`, `PerpCreated.ticket_figures`, a plan
    leg's `ticket`) gains `needs_confirmation`, `stop_room_warning` and
    `atr_warning` (Python's plan leg ticket stays the server's dict, with
    `needsConfirmation`, `stopRoomWarning` and `atrWarning`).
  - `PerpPlanLeg.needs_confirmation` is true above 10x OR with the stop-room
    warning, and the new `PerpPlanLeg.confirmation_warnings` says why; a fleet
    start takes a typed name for every such leg.
  - `PerpAgentConfig.warnings` (`perp_agent(id).config.warnings`): the
    warnings stated when the agent was created, empty for an older agent.
  - `perp_say` sends `confirmation_text` at any leverage (Rust
    `perp_say_confirmed`, CLI `say --confirm-name`): a 5x line whose stop
    leaves too little room needs it too.
  - Mixed-case Hyperliquid tickers (`kPEPE`, `kSHIB`, `kBONK`) are sent as
    given; the CLI no longer upper-cases the coin in the default name it
    tells you to type.
  - CLI: `preview` prints the warnings the name acknowledges and the
    `--confirm-name` to add (above 10x or with the stop-room warning);
    `create` and `say` add the flag to the server's sentence when it asks for
    the name; `plan` prints each leg's warnings to acknowledge; `agent`
    prints the warnings the agent was created with.
- Authorizing a Perpetuals agent and funding its Hyperliquid account are
  wallet signatures in the app; neither client nor the CLI offers them.
  Funding waits for the authorization, which sets the address withdrawals
  go to.

## 0.17.0

Both clients and the `ponk-cli` crate.

- **Collect all.** `claim_agents` (`POST /v1/agents/batch/claim`): every
  listed agent, or every managed agent with an open position, claims through
  its own mandate-checked claim with its fee taken as one claim takes it. The
  fees go to the owner's wallet by default (`destination` `connected`), or
  stay in each agent's wallet (`agent`); an EVM agent's always stay in its
  agent wallet. Rust: `claim_agents(&ids, destination)` and
  `claim_all_agents(destination)`. CLI: `ponk collect-all [ids...]
  [--keep-in-agent]`.
- **Batch outcomes.** `FleetBatch.unknown` (sent and not confirmed, code
  `outcome_unknown`: read the state, never retry blind) and
  `FleetBatch.skipped` (nothing to do and nothing sent, code
  `nothing_to_collect`, with the reason), on every batch kind.
- **One position shape.** `agent_positions` (`GET /v1/agents/{id}/positions`):
  `AgentPositions` of `PositionEnvelope` (`kind`, `venue`, `chain`, the
  chain's own `id`, `summary` with `Observed` value, cost basis, PnL and
  yield, `detail` with pool, geometry, range and reward token), on Solana
  and EVM alike.
- **One action route.** `agent_action` (`POST /v1/agents/{id}/actions/{action}`,
  `claim`, `compound` or `rebalance`): what the old routes run, refused in
  one sentence before any chain read when the venue cannot do it.
- **The registry.** `registry` (`GET /public/registry`, no key): chains, live
  product kinds, capability ids and every venue's support matrix per chain.
  `Registry.supports_on(venue, chain, capability)`.
- **Any wallet's value line.** `wallet_history`
  (`GET /public/wallet/{address}/history`, no key), gaps kept as gaps.
- **Farming rewards on Solana agents.** `AgentPerformance.rewards`
  (`RewardLine`), `rewards_claimable_usd` and the Solana `farm_rewards` block
  (`pending_usd`, `claimed_usd`, `fee_booked_usd`, the `*_unavailable`
  reasons, `mints` of `FarmRewardMint`), on Meteora DLMM, Meteora DAMM v2,
  Orca and Raydium. Python: `FARM_REWARD_FEE_BPS` (10%) and
  `FARM_REWARD_FEE_HOLDER_BPS` (9%). The vs-HODL span fields
  (`vs_hodl_fees_usd`, `vs_hodl_il_usd`, `vs_hodl_scope`, `vs_hodl_since`,
  `vs_hodl_unavailable`) are named too.
- **PancakeSwap Infinity Bin.** `pancakeswap_infinity_bin` (BNB Chain) in the
  EVM venue tables: a range venue whose pool id is the four part form, whose
  fees compound inside the bins (the agent claims and recenters, never
  compounds) and whose CAKE is claimed with no staking.
- **Feeds, follows, trackers, the board.** `token_x` and `token_y`
  (`TokenLabel`: `symbol`, `logo`) on feed rows and the agents activity
  strip, a call row's `call`, `AgentsActivity.checks`;
  `XDirectoryEntry.read_state` (`ok`, `unreadable`, `not_found`);
  `FollowState.following_count` and `viewer` (`ViewerCounts`);
  `LeaderboardRow.spark_from` and `spark_until`.
- **Smaller.** `Agent.kind` (`lp`). `Referral.share_bps`, a flat 10% (the
  tier ladder is no longer sent). Documented: `next_check_at` on
  `agent_decisions`, the take-profit ladder on `update_exits` for EVM agents,
  the copilot's risk words (`steady`, `balanced`, `aggressive`: 6%, 3%, 1%),
  one agent when no count is named, DAMM v2 legs, and the `skipped` pools on
  a `no_pool` refusal.

## 0.16.0

Both clients and the `ponk-cli` crate. The agents leaderboard, Calls, the X
Tracker and the Wallet Tracker now cover Solana, BNB Chain, Base, Ethereum,
Arbitrum and Robinhood Chain.

- **The chain filter.** `chains` on `leaderboard`, `calls_feed`, `top_calls`,
  `callers_board`, `x_feed`, `x_trending`, `x_callers`, `wallets_feed` and
  `wallet_activity`: a list of chain ids, or `all`. Every answer carries
  `chains`, the ids it covers. Rust: the `_on` methods, `CallsFeedQuery`, and
  `chains` on `XFeedQuery` and `WalletFeedQuery`.
- **The saved filter.** `feed_prefs` and `set_feed_prefs`
  (`GET` and `PATCH /v1/feed-prefs`): one choice per account, used by a
  signed-in read that names no chains.
- **EVM ids.** A token is a Solana mint or an EVM token id
  (`eip155:<chain id>:0x...`) on `x_token`, `calls_feed`, `call_preview`,
  `post_call` and the wallet feed's `token`; `call_preview` and `post_call`
  also take an EVM pool id and call the pool's token. A wallet is a Solana or
  an EVM address on `wallets_feed` and `wallet_activity`.
- **Calls on EVM tokens.** `Call.chain` and `Call.price_source` (`chainlink`,
  `onchain_pool`, `coingecko`, `defillama` or `dexscreener`). The Holder mark
  on an EVM call is the caller's own EVM agents whose pool holds the token.
- **X Tracker.** Each token a post names carries `chain`, and `chains` when
  the address is a token on several chains. `XToken.chain` and
  `XToken.price_source`. Rust: `XPost.tokens` is now `Vec<XPostToken>`.
- **Wallet Tracker.** `WalletEvent.chain` and `WalletEvent.explorer_url`;
  `WalletSource.evm`, the read state per EVM chain.
- **Leaderboard and recap.** `LeaderboardRow.chain`; `WeeklyRecap` with
  `best_agent.chain`.
- **CLI.** `ponk leaderboard --chains`, `ponk feed-prefs`,
  `ponk feed-prefs set`.
- **Liquidity shapes on EVM agents.** `spot`, `curve`, `bid_ask` and
  `spot_bid_ask` (`ponk.evm.SHAPES`), written as the config's
  `liquidity_shape`. On Uniswap v3 (Arbitrum, Ethereum, Robinhood Chain),
  Uniswap v4 (Arbitrum, Ethereum), PancakeSwap v3 and Infinity CL (BNB Chain)
  and Aerodrome Slipstream (Base) a shape other than Spot opens as several
  ranges managed as one position, `shape_ranges` `auto` (from live gas, within
  3% of the deposit) or 1 to 7 (`config.evm.shape_ranges`); on any other range
  venue it opens one range. Python: `shape` and `shape_ranges` on
  `create_evm_agent`, `ponk.evm.with_shape`, `SHAPE_VENUES`,
  `is_shape_venue`. Rust: `NewAgent::shape`, `NewAgent::shape_ranges`,
  `evm::with_shape`, `evm::ShapeRanges`. A shape on a full-range venue, or a
  range count where one range opens, is refused before a request.
- **One-sided ranges.** `down_pct` or `up_pct` of 0 is a band wholly above or
  below the price (`range_config` refused 0 before); both 0 is refused.
- **Shape quotes and shaped plans.** `evm_open_cost` takes `shape`, `ranges`,
  `amount_usd`, `range_pct`, `side`, `width_ticks` and `agent` and returns
  `shape` (the ranges it opens as now and the gas of each count against the
  3% limit); Rust: `OpenCostQuery`, `evm_open_cost_with`,
  `evm_open_cost_public_with`. `copilot_evm_plan` takes `shape` and
  `one_sided` (Rust: `copilot_evm_plan_shaped`) and each leg carries
  `EvmLegShape`. CLI: `--shape` and `--shape-ranges` on `create-evm-agent`,
  `--shape`, `--ranges`, `--amount-usd`, `--range-pct` and `--side` on
  `open-cost`, `--shape` and `--one-sided` on `plan`.
- **The exit fee.** A withdrawal or an exit from an agent that has opened a
  position pays 1% of what leaves (100 bps; 50 for a wallet holding 1,000,000
  PONK), taken in kind, on every chain. `Agent.exit_fee_bps`,
  `PonkPerks.exit_fee`, `Withdrawal.exit_fees` and `Withdrawal.exit_fee_bps`
  (what an EVM withdrawal or exit paid), and `exit_yield_fee_bps` and
  `exit_swap_fee_bps` on `EvmOpenCost`. The docs that said no exit fee is
  charged are corrected. Python: `ponk.EXIT_FEE_BPS`,
  `ponk.EXIT_FEE_HOLDER_BPS`. CLI: `open-cost` prints the exit fee.
- **Typed answers.** Python `calls_feed` returns `CallsFeed`,
  `callers_board` returns `CallersBoard` and `weekly_recap` returns
  `WeeklyRecap` (each was the decoded body; `raw_json` keeps it). Rust keeps
  its 0.15.0 signatures and adds `calls_feed_with`, `callers_board_on` and
  `weekly_recap_typed`.
- **Fixed: calls read camelCase.** `Call` and `CallPreview` now read the
  API's camelCase keys (`priceUsd`, `multipleNow`, `hasPosition`, ...), which
  0.15.0 left `None`.

## 0.15.0 (2026-11-10)

Both clients and the `ponk-cli` crate. Ponk agents now run on five EVM chains
beside Solana: Ethereum, Arbitrum, Base, BNB Chain and Robinhood Chain.

- **Chains and venues.** `chain` is on every agent, position, wallet view and
  mandate: `solana`, `ethereum`, `arbitrum`, `base`, `bsc` or `robinhood`. The
  EVM venue ids are `uniswap_v2`, `uniswap_v3`, `uniswap_v4` (Ethereum,
  Arbitrum, Robinhood Chain), `pancakeswap_v2`, `pancakeswap_v3`,
  `pancakeswap_infinity_cl` (BNB Chain) and `aerodrome_slipstream`,
  `aerodrome_classic` (Base). The tables are `ponk.evm` in Python and
  `ponk::evm` in Rust, with `venue_chains`, `is_full_range_venue` and
  `stake_reward_token`.
- **CAIP ids.** `pool_id`, `token_id`, `native_token_id`, `v4_pool_id` (the
  pool manager and the 32 byte pool id, for Uniswap v4 and PancakeSwap
  Infinity CL), `position_nft_id`, `parse_evm_id` and `chain_of`. A Solana
  address or an id on a chain ponk does not run on is never read as one.
- **Pools.** `evm_chains` (`GET /public/evm/chains`), `evm_pools`
  (`GET /public/evm/{chain}/board?venue=`), `evm_pool`
  (`GET /public/evm/pools/{id}`) and `evm_token`
  (`GET /public/evm/tokens/{id}`), each with its `/v1` twin (`public=False` in
  Python, the `_keyed` methods in Rust). A pool carries its fee tier in
  percent, `dynamic_fee`, TVL, volume and LP fees per window, `farm`
  (`token`, `live`, `apr_pct`), the hook, and `flags()`: `unverified_token`,
  `hook_not_agent_eligible`, `under_1h_old`.
- **Open cost.** `evm_open_cost` (`GET /v1/evm/{chain}/open-cost`): the
  measured gas of the first open, the exit reserve and the least to hold, in
  wei, and the two fee rates a key's agents pay (150 and 1500 basis points).
  The keyless route states the rates of an agent created on ponk.exchange.
- **Create.** `create_evm_agent` (`POST /v1/agents` with `chain`): the range
  as `down_pct` and `up_pct` fractions on a range venue, compound and hold on
  a full-range venue, `stake` for CAKE or AERO, and `withdrawal_address`.
  Rust: `NewAgent::evm_range`, `NewAgent::evm_full_range`, `.stake()`,
  `.withdrawal_address()`, `.chain()`. `create_agent` takes `chain` and
  `withdrawal_address` too. `ponk.evm.range_config` builds the config the
  server's own planner sends.
- **Read an EVM agent with the methods you already use.** `agent_wallet`
  answers the EVM view (`address`, `native_symbol`, `balance_wei`,
  `reserve_wei`, `min_open_wei`, `withdrawable_wei`, `balance_usd`,
  `native_usd`, `withdrawal_address`, `mandate_status`), `agent_position` is
  in ticks with `bin_step`, `chain` and `staked`, `agent_performance` adds
  `farm_rewards` (`token`, `pending_amount`, `pending_usd`, `harvested_usd`,
  `staked`, `apr_pct`, `apr_basis`), `pnl_note` and `figures_unavailable`,
  and `agent_decisions`, `agent_value_history`, `agent_mandate` and
  `list_positions` cover EVM agents. `pnl_pct` and `drawdown_pct` on the
  performance view are fractions on every chain.
- **Control.** `pause_agent`, `resume_agent` and `update_config` work on an
  EVM agent; `set_stake_rewards` sends `{"evm": {"stake": bool}}`. `withdraw`
  and `exit_agent` return what the call really sent: `tx_hashes`,
  `amount_wei`, `received` (`token`, `amount`, `tx_hash`), `status` and
  `sentence`.
- **Copilot.** `copilot_evm_plan`, `copilot_evm_get_plan` and
  `copilot_evm_start` (`/copilot/evm/plans`): one sentence in dollars across
  one or more chains, with `total_usd`, `funding_by_chain`, the legs, what
  was left out and why, and after a start the agents, `sign_urls` and
  `fleet_id`. `evm_fleet` (`GET /agents/evm/fleet`) lists every EVM agent and
  what it needs.
- **The fund-and-sign link.** `fund_link` and `fund_links` build
  `https://ponk.exchange/agents/fund?a=<id>:<amount>`, 40 agents to a link,
  by the rule the page parses. An EVM agent is listed with 0. The clients
  expose the mandate's status and this link; signing stays in your own
  wallets on ponk.exchange.
- **CLI**: `chains`, `evm-pools`, `evm-pool`, `open-cost`, `create-evm-agent`,
  `wallet`, `fund-link`, `evm-fleet`, `plan`, `start-plan` and `exit`.
  `agents` and `agent` show the chain, `agent` shows farm rewards, and
  `withdraw` prints an EVM withdrawal in the server's own sentence.
- **Fixed, Rust**: `list_positions` failed to decode for an account holding
  an EVM position, because that row's `fees_claimable_x.raw` is a decimal
  string. `TokenAmount.raw` now reads a number or a string.
- **Python**: `Agent` gains `activation_fee_bps`, `waiting` and
  `pool_warning`, which the Rust client already had, and
  `ACTIVATION_FEE_API_BPS` (150) and `ACTIVATION_FEE_API_HOLDER_BPS` (75).
- **Rust, breaking for struct literals**: `NewAgent` gains `chain` and
  `withdrawal_address`, and `Error` gains `InvalidArgument`. Build a
  `NewAgent` with `NewAgent::new` and match `Error` with a wildcard arm.

Solana behaviour is unchanged: every earlier test passes as it was.

## 0.14.0 (2026-11-05)

Both clients and the `ponk-cli` crate. The Python client skips 0.13.0 (that
release was Rust only), so the two version numbers line up again.

- **Meteora DAMM v2** (`meteora_damm_v2`) is a venue in both clients and the
  CLI. A position there is a share of the pool with NO range, so nothing on it
  takes a bin, a tick or a width, and only `monitor_only` and `fee_collector`
  agents run on it. New self-custody builders, each returning an UNSIGNED
  transaction for the `owner` you name, with no key needed:
  `damm_v2_open_prepare` (`POST /public/lp/meteora_damm_v2/open/prepare`:
  `pool_address`, `owner`, `amount_x`, `amount_y` in base units sent as
  strings, optional `max_slippage_bps`; the result names `position_address`
  and `position_nft_mint`) and `damm_v2_claim_prepare`
  (`POST /public/lp/meteora_damm_v2/claim/prepare`: `pool_address`,
  `position`, `owner`; Ponk's fee review in `fee`, drafts in
  `fee_event_ids`).
- **Meteora DAMM v2 agents run autonomously.** The server put the venue on
  its autonomy allow-list on 2026-11-05, after every managed leg was simulated
  through its executor against live mainnet pools. A `fee_collector` created
  with no `position_address` opens its own share of the pool from its agent
  wallet once it is funded and autonomous (`set_autonomous` under a mandate
  signed in the app): it holds back the venue's SOL reserve, swaps part of the
  SOL into the pool's other token at the pool's own deposit ratio, and needs
  at least $5 deployable. It then compounds (`compound` reaches DAMM v2) or
  claims with Ponk's fee, exits on `stop_loss_price`, `take_profit_price` and
  the PnL thresholds (`price_stop_drop_pct` is still refused there), and
  `exit_agent` claims, drains and closes the position; a position whose
  liquidity is fully locked is claimed and kept, and the exit reports it
  incomplete. An agent that is not autonomous still needs a position you
  hold. No client method changed for this: the docstrings say it.
- **Add and withdraw for any owner**: `lp_add_liquidity_prepare`
  (`POST /public/lp/{dex}/add-liquidity/prepare`, `meteora_damm_v2`, `orca`
  or `raydium`) and `lp_withdraw_prepare_public`
  (`POST /public/lp/{dex}/withdraw/prepare`, `meteora_damm_v2`, `orca`,
  `raydium` or `ponk_clouds`). The key route `lp_withdraw_prepare`
  (`POST /v1/lp/{dex}/withdraw/prepare`) documents `meteora_damm_v2` too.
  `Prepared` gains `position_nft_mint`, `fee` and `closes_position` (a DAMM v2
  withdraw says whether it also closes the position).
- **Pool history**: `pool_history` (`GET /public/pools/{dex}/{address}/history`,
  `resolution` `day` or `hour`, `buckets` up to 90 days or 96 hours) and its
  key-budget twin (`public=False` in Python, `pool_history_keyed` in Rust,
  `GET /v1/pools/{dex}/{address}/history`). Volume, fees, LP and protocol
  fees, fee rate and TVL per bucket on Meteora DLMM, Orca and Raydium, each
  field's source in `sources`, the LVR edge where measured. A bucket no source
  has is absent, never zero.
- **The sell check on a pool read**: `PoolSnapshot` gains `sell_warning`,
  `mispricing_warning` and `price_divergence` (and, in Python, the
  `token_price` fields the Rust client already had). Advice, never a block.
- **Copy alerts**: `NotifySettings` gains `copy_alerts` (push and Telegram for
  every action a Copy LP follow completes) and `comments_telegram`, and
  `update_notify_settings` sets either.
- The Rust Discover board's `OppSources` gains `damm_v2` (`dammV2` on the
  wire).
- CLI: `ponk pool` probes `meteora_damm_v2` and accepts it in `--dex` (its
  zero-filled bin step and active bin print as a dash), prints the price and
  sell warnings when the pool has them, and `ponk pools` labels DAMM v2 rows
  and says when that source did not answer.

## 0.13.0 (2026-11-04)

Rust only; the Python client is unchanged at 0.12.0.

- **A command line.** `rust/cli` is a new crate, `ponk-cli`, whose binary is
  `ponk`: `pools` (the Discover board across Meteora DLMM, Orca Whirlpools and
  Raydium CLMM, or a Meteora board view with `--view hot|new|volume|tvl`),
  `pool <address>` (probes the venues unless `--dex` names one), `agents`,
  `agent <id or public slug>`, `create-agent`, `pause`, `resume`, `withdraw`,
  `leaderboard` and `whoami`. Configuration is `PONK_API_KEY`, `PONK_API_URL`
  and `PONK_WEB_URL`; `--json` prints the raw response for the same request.
  Tables are aligned, and a figure the server did not send is a dash, never a
  zero. Install: `cargo install --git
  https://github.com/ponkexchange/ponk-sdk ponk-cli`.
- **Pool market lists**, in the Rust client: `hot_pools` (the app's Meteora
  pool board and its views), `opportunities` (the Discover board: Meteora,
  Orca and Raydium in one read, each row with both legs' risk reads and
  per-window volume and fees, plus per-source health in `ok`) and
  `dlmm_pools` (the venue's paginated DLMM list; its `apr` is percent per
  DAY, as upstream reports it). The two app-served boards read from a new
  `web_url` (derived from the base URL, or set on the builder), and never
  carry the API key.
- **Raw escape hatches**: `post_json` beside the existing `get_json`, and
  `get_web_json` for the web origin.
- `Agent` now carries `activation_fee_bps`, `waiting` and the create
  response's `pool_warning` (the deploy gate warns, it never refuses), and
  `PoolSnapshot` the `token_price` fields the pool route serves.

## 0.12.0 (2026-11-02)

Added, in the Python client:

- **Live social stream.** `stream_social()` opens `GET /public/social/stream`
  and yields a `StreamEvent` as each event happens, indefinitely: one `ready`
  on connect, a `row` per event, and a `resync` when the client should reload
  from `live_feed`. `stream_social(public=False)` streams your own following
  graph from `GET /me/social/stream` and needs a key. The transport is
  Server-Sent Events, not a WebSocket: the API exposes no WebSocket, and the
  client parses the event stream with the standard library, so the Python
  client still has zero runtime dependencies. `examples/stream.py` prints the
  public feed as it moves.

The Rust client caught up to the Python client at this version (it had stayed
at 0.7.0 while the Python client moved through 0.8.0 to 0.11.0). It now has the
copilot (`copilot_parse`, `copilot_plan`, `copilot_get_plan`, `copilot_replay`,
`copilot_wait`, `copilot_start`, `copilot_fleets`, `copilot_fleet`,
`copilot_stop_fleet`, `copilot_tighten_stop`), the people and social graph
(`profile`, `followers`, `following`, `person_activity`, `person_positions`,
`people_search`, `recommended_people`, `similar_people`, `people_board`,
`live_feed`, `follow_person`, `unfollow_person`, `my_recommended`,
`dismiss_recommended`, `my_following`, `following_feed`), the live social
stream (`stream_social`, over a `SocialStream` that yields a `StreamEvent` per
frame, parsed from the response body with no extra dependency), the privacy
and exit-to-SOL methods (`privacy`, `set_privacy`, `answer_privacy_prompt`,
`get_exit_to_sol`, `set_exit_to_sol`), the one-call order helpers
(`orders_sign_in`, `place_order`), `exit_agent` with the to-SOL choice,
`copy_agent`, `mandates`, `tracked_lps`, `top_calls`, `wallet_pnl`, `x_account`
and `call`. `examples/stream.rs` prints the public feed as it moves. The one
Python surface left out is `iter_fleet`, whose collected form is the existing
`fleet_all`.

## 0.11.0 (2026-10-29)

Added, in the Python client (the Rust client stays at 0.7.0):

- **People search.** `people_search(q, cursor=None)`: accounts by @handle
  (the @ is optional), creator handle, /r/ code or display name, from the
  first letter, twenty a page, each with its follower count. No key needed.
- **Who to follow.** `recommended_people` (no key), `similar_people(key)`,
  `my_recommended` and `dismiss_recommended(key)`, each person with the
  reason they are suggested.
- **Every mandate at once.** `mandates()`: each autonomous agent's mandate
  state (`active`, `expiring`, `expired`, `none`) with its renew link, and
  `renew_all_url` to sign every renewal on one page.
- **Deploy past the pool checks.** `create_agent(..., accept_pool_risk=True)`
  (and `accept_pool_risk` on a `create_agents` element) creates the agent on a
  pool the deploy gate calls young, thin, quiet or unsettled, after you have
  read its reason.
- **Copilot.** A plan that names a new token keeps its pools below the checks
  with `warnings` on each leg, and an `unverified_token` or `ambiguous_token`
  refusal carries `suggestions` (mints, most liquid first). Documented on
  `CopilotPlan`; the fields arrive in `plan` and `refusal` as before.

Changed:

- Every account is public. `privacy`, `set_privacy` and `answer_privacy_prompt`
  answer the public state and the server ignores their writes.
- Any account can post a call on any token; a position earns the Holder mark.
- The app's default mandate is 365 days (was 30).

## 0.10.0 (2026-10-28)

Added, in the Python client (the Rust client stays at 0.7.0):

- **People.** Public profiles for every @handle and /r/ code (`profile`),
  followers and following lists, a person's activity and open positions, the
  people board and the public live feed, no key needed. With an API key:
  `follow_person`, `unfollow_person`, `my_following` and `following_feed`.
- **Privacy.** `privacy`, `set_privacy` (public or private, show wallet, show
  dollar amounts, share swaps) and `answer_privacy_prompt`. The
  leaderboard-privacy methods keep working.
- **Activation fee.** `PonkPerks.activation_fee` (1%, 0.5% for a 1M $PONK
  holder), `FeeEvent.source == "activation"`, and `ACTIVATION_FEE_BPS`,
  `ACTIVATION_FEE_HOLDER_BPS`, `ACTIVATION_REFERRER_BPS` (the referrer's 0.25%).
- **Trackers and calls.** `wallet_pnl`, `tracked_lps`, `x_account`,
  `top_calls`, and `x_feed(first_calls=True)`.

## 0.9.0 (2026-10-28)

Added, in the Python client:

- **Exit to SOL.** `exit_agent`, `exit_agents` and `custody_exit` take an
  optional `to_sol`: `True` swaps the closed position's leftover tokens to SOL
  before the sweep (ponk fee 0.2% of the swapped amount), `False` sends them as
  they are with no swap and no fee, omitted uses the agent's own setting
  (default `True`). A withdrawal swaps nothing and takes no `to_sol`.
  `Withdrawal.exit_swaps` (`ExitSwapLeg`: swapped, kept with its reason, or
  outcome unknown with its signature) and `Withdrawal.exit_notes` report each
  token. `get_exit_to_sol` and `set_exit_to_sol` (`ExitToSol`) read and write
  the agent setting that automatic exits (stops, kills, step-outs) honour.

## 0.8.0 (2026-10-28)

- Ponk Copilot works with an API key as well as a wallet session: one sentence to a plan, a 30-day replay against holding, a signing link that funds the fleet, the live fleet read, stop and close. A read-scope key plans and reads; a trade-scope key starts and stops. Fleets started with a key pay the API fee (15%), a wallet session pays the web fee.

Added, in the Python client:

- **The copilot**, wallet session only: `PonkClient(session_token=...)` and
  `copilot_parse`, `copilot_plan`, `copilot_get_plan`, `copilot_replay`,
  `copilot_wait`, `copilot_start` (agents in dry run, unsigned funding, the
  signing page), `copilot_fleets`, `copilot_fleet`, `copilot_stop_fleet` and
  `copilot_tighten_stop`, over `/copilot/...`. These methods never send the
  API key; without a session they raise `PonkError` and send nothing.
  The grammar is SOL only (a dollar amount or a share of the wallet is
  refused, never converted), a fleet is 1 to 8 agents, a token can be named by
  its symbol (resolved to a mint, an ambiguous one refused) or its mint, and
  only Meteora DLMM pools are planned. A plan can start only once its 30 day
  replay is done. `CopilotPlan.signed_in`, `CopilotStart.funding_state` and
  `CopilotFleet.exit` / `funding` carry what the fleet still needs and which
  exits failed, by name; `copilot_stop_fleet` on a stopping fleet retries only
  the failed exits.

## 0.7.0 (2026-10-23)

Everything a user can do on ponk.exchange, now from a key. Added, in both the
Python and the Rust client:

- **Swap orders** (Jupiter Trigger V2 limit, trailing, take-profit and
  stop-loss brackets, and Jupiter Recurring DCA, time based or inside a price
  or market cap band). Two doors, neither signs:
  - `plan_orders` (`POST /v1/orders/plan`): validate up to ten orders and any
    cancels and get ONE link on ponk.exchange where your wallet signs them
    all. Python helpers `limit_order`, `tp_sl_order`, `dca_order` (Rust:
    `OrderIntent::limit`, `::trailing`, `::dca`) build the intents.
  - Self-sign, for a program that holds its own wallet key:
    `orders_challenge` / `orders_verify` (Rust: `orders_verify_message`,
    `orders_verify_transaction`), `orders_refresh`, `orders_logout`,
    `order_mint_support`, `craft_order_deposit` (an UNSIGNED deposit),
    `create_price_order`, `create_dca_order`, `cancel_order` (an UNSIGNED
    withdrawal), `confirm_order_cancel`, `list_orders`, and the batches
    `cancel_orders` (by id or all) and `confirm_order_cancels`. Python adds
    `orders_sign_in(sign_message)` and `place_order(..., sign_transaction)`,
    which take YOUR signing callback; the SDK still holds no key.
  - The Jupiter access token is an argument of each call, sent as
    `X-Jupiter-Session`, never stored. The wallet is always the key's own.
    Create and confirm take the fund timeout; a 504 `outcome_unknown` there
    means the transaction may have landed, so read `list_orders` and never
    retry blindly. Ponk adds no fee to orders, as on the site.
- **Copy and follow:** `copy_source`, `follow_status`, `follow_leader`,
  `update_follow`, `unfollow_leader`, `answer_follow_offer`,
  `list_copy_follows`, `follow_leaders` (batch, `POST /v1/agents/follow/batch`),
  `follow_many` (batch slug follows, `POST /v1/follows/batch`), and Copy LP:
  `wallet_follow` (size %, cap, pool filter, auto or ask), `unfollow_wallet`,
  `answer_wallet_offer`, `copy_log`, `copy_referral`, `attach_copy_referral`.
- **The self-custody loop** (unsigned builds for your own wallet, then a mark
  call with the signature): `agent_rebalance_prepare`,
  `agent_rebalance_prepare_split`, `agent_rebalance_prepare_open`,
  `agent_rebalance_mark`, `agent_fees_prepare`, `agent_fees_mark`,
  `agent_fees_confirm`, `position_open_prepare`, `position_mark_tx`,
  `position_rebalance_split`, `position_rebalance_open`,
  `position_rebalance_tick`, `position_compound_prepare`,
  `position_claim_prepare`, `lp_withdraw_prepare` (Meteora, Orca, Raydium and
  Ponk Clouds; Clouds is withdraw only while it is closed to new liquidity),
  `reclaim_wsol_prepare`, `stranded_positions`, `cleanup_position_prepare`,
  `positions_sync`, `share_position_telegram`, `clouds_referrals`,
  `clouds_referral_claim_prepare`.
- **Public Ponk Calls reads:** `calls_feed`, `callers_board`, `caller`
  (Python also `call`), no key needed.
- **Account:** Ponk Calls (`call_preview`, `post_call`, `delete_call`), Web
  Push (`push_settings`, `set_push_prefs`, `push_subscribe`,
  `push_unsubscribe`, `push_test`), the share-card looks (`pnl_card`,
  `set_pnl_card`, `referral_card`, `set_referral_card`), referral codes and the
  Creator application (`set_referral_code`, `add_referral_code`,
  `apply_creator`), leaderboard privacy (`leaderboard_privacy`,
  `set_leaderboard_privacy`, `agent_visibility`, `set_agent_visibility`),
  `clear_logs` (`DELETE /v1/logs`; the fund ledger is never deleted),
  `weekly_recap`, `my_ponkillionaires`, `telegram_status`.
- **`rank_presets`** (`POST /v1/presets/rank`): every wizard preset and your
  saved models replayed on one pool's window by the site's own Plot engine,
  ranked by net result, in one call. Six a minute per account, cached.

Still app only, by design: minting a custody mandate, API keys, webhooks and
linking Telegram.

Versions: Python and Rust 0.6.0 to 0.7.0.

## 0.6.0 (2026-10-23)

Added, in both the Python and the Rust client:

- **Agent fleets.** Create, fund, read and close many agents in one call.
  `create_agents` (`POST /v1/agents/batch`, each agent with its own wallet),
  `fund_prepare` (`POST /v1/agents/fund/prepare`: UNSIGNED transfers from your
  wallet to your agents' wallets, as few transactions as fit, plus signing
  links on ponk.exchange), `fleet` (`GET /v1/agents/fleet`, paged) with
  `fleet_all` (and `iter_fleet` in Python) following `next_offset`,
  `exit_agents` / `withdraw_agents` (`POST /v1/agents/batch/exit` and
  `/withdraw`, by id or all; Rust: `exit_all_agents`, `withdraw_all_agents`)
  and `get_batch` (`GET /v1/agents/batch/{batch_id}`) for what was still
  running when the response was written.
- `create_agent_wallet` (`POST /v1/agents/{id}/wallet`, idempotent).
- **Agent actions:** `rebalance`, `collect_fees` (destination `agent` or
  `connected`, never an address), `rename_agent` (`PATCH /v1/agents/{id}`),
  `delete_agent` (`DELETE /v1/agents/{id}`).
- **Agent reads:** `agent_proof` (cost and earnings per action) and
  `agent_range_history`.
- **Legacy shared wallet:** `custody_withdraw`, `custody_exit`.
- **Account:** `portfolio`, `portfolio_history`, `list_transactions`,
  `list_risk_events`, `list_fees`, `fee_summary`; notifications (list,
  unread count, read all, read, dismiss); recommendations (list, get, review,
  approve, dismiss, snooze); `notify_settings` / `update_notify_settings`;
  saved presets (list, create, update, delete).
- Python example `examples/fleet.py`: open 10 dry-run agents, fund them with
  one signature, read the fleet, exit them all.

Changed:

- `AgentWallet` gained `withdrawable_lamports` and
  `token_accounts_with_value`.
- Python: `create_agents` requires a boolean `dry_run` on every element, as
  `create_agent` does. Rust: a response with an empty body (a 204) decodes as
  JSON null, so `()` results work.

Neither client signs or holds a key. `fund_prepare` returns unsigned
transactions; your wallet signs them. Minting a custody mandate, API keys and
webhooks stay app only.

Versions: Python and Rust 0.5.0 to 0.6.0.

## 0.5.0 (2026-10-23)

Added, in both the Python and the Rust client, all with no key needed:

- **Live agents activity.** `agents_activity()` reads
  `GET /public/agents-activity`: the board agents' confirmed actions of the
  last 24 hours and every live hold, with the hold reason and check count. No
  event carries an agent id, a slug, a name or a wallet.
- **Weekly Ponkillionaires.** `ponkillionaires_week()` reads
  `GET /public/ponkillionaires/week`: this week's standings, the prizes (the
  following week's agent fee rate plus points) and last week's winners.
- **X Tracker.** `x_feed`, `x_trending`, `x_callers`, `x_token`, `x_accounts`
  and `x_status` (`/public/x/*`).
- **Wallet Tracker.** `wallets_feed`, `wallets_defaults`, `wallets_status`
  and `wallet_activity(address)` (`/public/wallets/*`).

Changed:

- **Referral tiers.** `Referral` gained `tier` (`current`, `share_bps`,
  `referred_fees_usd`, `window_days`, `next`) and `programme` (`ladder`,
  `window_days`). One level only: 20% of ponk's platform fee, 25% from $1,000
  and 30% from $5,000 of referred platform fees over the trailing 30 days.
- `PublicLink.path` is documented as `/ponkillionaires/<slug>`, which is what
  the server sends.
- Python: models can read camelCase responses (the trackers and the weekly
  race) while exposing snake_case attributes. Rust: `XFeedQuery` and
  `WalletFeedQuery` carry the feed filters.

Not added: following X accounts, tracked wallets, live copy follow
(`/agents/{id}/follow`, `/me/copy-follows`), mandate reminder settings and the
PnL and referral card settings. Those are app session routes that take a
wallet sign-in, not an API key, so a key-based client cannot call them.

Versions: Python and Rust 0.4.0 to 0.5.0.

## 0.4.0 (2026-10-21)

Added, in both the Python and the Rust client:

- **Top Ponkillionaires, no key needed.** `leaderboard(window)` reads the
  public board of shared agents ranked against holding (`24h`, `7d`, `30d`,
  `all`); `public_agent(slug)` reads one profile; `public_agent_value_history`
  reads its value chart.
- **Copy an agent.** Every leaderboard row and profile carries a `copy` block
  (venue, pool, strategy, config). Python: `copy_agent(slug_or_row, ...)`.
  Rust: `row.copy.to_new_agent(name, wallet)` then `create_agent`.
- **Share and follow.** `share_agent` / `unshare_agent` / `get_public_link`
  (`/v1/agents/{id}/public-link`), `follow` / `unfollow` / `list_follows`
  (`/v1/follows`).
- **Points, Season 1.** `points()`, `points_leaderboard()` and the public
  `public_points_leaderboard()`.
- **Referrals and Creators.** `referral()`, `creator_dashboard(days)`,
  `check_handle(handle)`, `claim_handle(handle)` (a handle makes the account a
  Creator) and the public `resolve_referral(code)`.
- **Agent reads.** `agent_value_history(id, range)` and
  `agent_decisions(id, hours, limit)`.
- **Settings edits.** `update_config`, `update_exits`, `set_auto_compound` and
  `optimize_draft`. Documented keys now include keep side, Meteora reshape,
  cooldown (`cooldown_sec`) and daily cap (`max_rebalances_per_day`), the
  market cap, position value and value plus fees take profits, and the Degen
  Mode bin step filter (`min_bin_step`, `max_bin_step`).
- Rust example `leaderboard`.

Versions: Python 0.3.0 to 0.4.0. Rust 0.2.0 to 0.4.0, to line the two up.

## 0.3.0

Python: `agent_mandate`, `set_autonomous`, `range_cost`, `get_json`, and
`create_agent` requires `dry_run`. Rust: mandates, autonomy, range cost and
webhook verification.
