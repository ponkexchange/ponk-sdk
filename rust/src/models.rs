//! Typed results for the ponk public API.
//!
//! Each type mirrors one response shape served by `apps/api/src/routes`. Field
//! names are the JSON keys, so a value here is the value the server sent,
//! never a derived or rounded one.
//!
//! Two conventions run through all of it:
//!
//! * Every struct is `#[serde(default)]`, so a field the server stops sending
//!   decodes as `None` instead of failing the whole call.
//! * `Option<String>` on a USD field is not laziness. Those figures arrive as
//!   decimal strings because a float would round money, and `None` means the
//!   figure could not be computed honestly, most often an unpriceable pool.
//!   `None` is unknown, never zero. Parse with your decimal type of choice.

use serde::{Deserialize, Serialize};

/// Health of the API and the two things it cannot work without.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Health {
    pub status: Option<String>,
    /// RFC 3339.
    pub time: Option<String>,
    pub checks: Option<HealthChecks>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HealthChecks {
    pub database: Option<ComponentStatus>,
    pub helius: Option<ComponentStatus>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ComponentStatus {
    pub healthy: Option<bool>,
    pub detail: Option<String>,
    pub latency_ms: Option<u32>,
}

/// One pool, decoded from its on-chain account.
///
/// `current_price` is RAW: token-Y base units per token-X base unit, NOT
/// decimal adjusted. [`PoolSnapshot::human_price`] does the conversion.
///
/// `tvl_usd`, `volume_24h` and `fees_24h` come from market data rather than
/// the account, and are `None` when that data is unavailable.
///
/// On `meteora_damm_v2` a position is a share of the whole pool with no bins,
/// so `bin_step` and `active_bin_id` arrive as `0` and carry no meaning there.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolSnapshot {
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub token_x_mint: Option<String>,
    pub token_y_mint: Option<String>,
    pub token_x_decimals: Option<u8>,
    pub token_y_decimals: Option<u8>,
    pub bin_step: Option<u16>,
    pub active_bin_id: Option<i32>,
    pub current_price: Option<String>,
    pub tvl_usd: Option<String>,
    pub volume_24h: Option<String>,
    pub fees_24h: Option<String>,
    /// The pool's BASE swap-fee tier as a percent, for example `0.20` is
    /// 0.20%. On Meteora this is the base half only: a swap also pays a
    /// variable half that moves with volatility, so do not build a slippage
    /// floor out of this number.
    pub base_fee_pct: Option<f64>,
    /// RFC 3339.
    pub fetched_at: Option<String>,
    /// The volatile leg priced in the quote leg, human units: exactly what a
    /// `take_profit_price` or `stop_loss_price` is compared against. `None`
    /// when the pool price is not a finite positive number.
    pub token_price: Option<f64>,
    /// The mint `token_price` is quoted in (the quote leg).
    pub token_price_quote_mint: Option<String>,
    /// The mint `token_price` prices (the volatile leg).
    pub token_price_base_mint: Option<String>,
    /// Pool price against the pair's market price, a non-negative fraction
    /// (0.02 is 2%). `None` when either leg has no market price.
    pub price_divergence: Option<f64>,
    /// One plain sentence when the pool trades more than 3% off the pair's
    /// market price. Advice, never a block.
    pub mispricing_warning: Option<String>,
    /// One plain sentence when the honeypot sell check found a reason a leg
    /// may not be sellable: a risky Token-2022 extension, no route back into
    /// SOL, or a round trip worth a small fraction of its cost. Advice, never
    /// a block; an unreadable mint or an errored probe never warns.
    pub sell_warning: Option<String>,
}

impl PoolSnapshot {
    /// `current_price` as a human quote-per-base price.
    ///
    /// Returns `None` rather than a guess when the price or either decimals
    /// field is missing. `f64` is fine for display; it is not a money type,
    /// so do not settle a trade with it.
    pub fn human_price(&self) -> Option<f64> {
        let raw: f64 = self.current_price.as_deref()?.parse().ok()?;
        let dx = i32::from(self.token_x_decimals?);
        let dy = i32::from(self.token_y_decimals?);
        Some(raw * 10f64.powi(dx - dy))
    }
}

/// What one $PONK holder tier pays for one fee: `tier` (`1m` or `5m`), the
/// rate in basis points and in percent.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PonkTierRate {
    pub tier: Option<String>,
    pub bps: Option<u16>,
    pub percent: Option<f64>,
}

/// One $PONK holder tier: `tier` (`1m` or `5m`), the whole PONK it takes and
/// the percent it takes off every agent fee (10 or 20).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PonkTierInfo {
    pub tier: Option<String>,
    pub threshold_ui: Option<u64>,
    pub discount_percent: Option<u16>,
}

/// The tier above a wallet's own and the whole PONK still needed for it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PonkNextTier {
    pub tier: Option<String>,
    pub threshold_ui: Option<u64>,
    pub shortfall_ui: Option<f64>,
    pub discount_percent: Option<u16>,
}

/// One fee rate, undiscounted and as actually charged to a wallet.
///
/// `base_*` is the list rate, `effective_*` is what this wallet pays right
/// now, and `holder_*` is what a 1,000,000 PONK holder pays whether or not
/// this wallet qualifies today. `tiers` is what each holder tier pays,
/// lowest first (1M PONK: 10% off, 5M PONK: 20% off; they do not stack).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FeeRates {
    pub base_bps: Option<u16>,
    pub effective_bps: Option<u16>,
    pub base_percent: Option<f64>,
    pub effective_percent: Option<f64>,
    pub holder_bps: Option<u16>,
    pub holder_percent: Option<f64>,
    pub tiers: Vec<PonkTierRate>,
}

impl FeeRates {
    /// The rate the holder tier `tier` (`1m` or `5m`) pays, if listed.
    pub fn rate_for(&self, tier: &str) -> Option<&PonkTierRate> {
        self.tiers.iter().find(|t| t.tier.as_deref() == Some(tier))
    }
}

/// $PONK holder benefits for one wallet.
///
/// Two holder tiers that do not stack, the higher one wins: 1,000,000 PONK
/// takes 10% off every agent fee, 5,000,000 PONK takes 20% off. `tier` is
/// this wallet's (`none`, `1m` or `5m`), `next_tier` the tier above it with
/// the PONK still needed (`None` at the top), `tiers` every tier, lowest
/// first. `threshold_ui` and `shortfall_ui` are the first (1M) tier's;
/// `discount_percent` is this wallet's own tier's, or the 1M tier's when it
/// holds none. Each fee's `tiers` lists what each tier pays.
///
/// `api_agent_fee` is the rate an agent created through this API pays, which
/// is higher than `managed_agent_fee`, the rate for an agent created in the
/// app. The rate is fixed when the agent is created and follows it for life.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PonkPerks {
    pub mint: Option<String>,
    /// Whole PONK required to qualify.
    pub threshold_ui: Option<u64>,
    /// This wallet's live PONK balance, in whole PONK.
    pub balance_ui: Option<f64>,
    pub holds: Option<bool>,
    /// Whole PONK still needed to qualify. Zero when already qualifying.
    pub shortfall_ui: Option<f64>,
    /// Percent OFF the rate for holders, so `10` means a tenth off.
    pub discount_percent: Option<u16>,
    /// This wallet's holder tier: `none`, `1m` or `5m`.
    pub tier: Option<String>,
    pub next_tier: Option<PonkNextTier>,
    pub tiers: Vec<PonkTierInfo>,
    pub managed_agent_fee: Option<FeeRates>,
    pub api_agent_fee: Option<FeeRates>,
    pub non_custodial_agent_fee: Option<FeeRates>,
    /// The one-time fee on an agent's first open, lower for a holder.
    pub activation_fee: Option<FeeRates>,
    /// The exit fee on what an agent that has opened a position sends its
    /// owner, of the amount withdrawn, lower for a holder. An agent that
    /// never opened a position pays none.
    pub exit_fee: Option<FeeRates>,
}

/// What a key is and what it may do.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WhoAmI {
    /// The wallet that minted this key. Everything it can reach belongs to it.
    pub wallet_address: Option<String>,
    /// `read` or `trade`.
    pub scope: Option<String>,
    /// Which key answered, so several integrations can be told apart.
    pub key_id: Option<String>,
}

/// One agent.
///
/// `wallet_source` is `external` (you sign every action) or `managed` (the
/// agent signs autonomously under a custody mandate you signed once in the
/// app). `origin` is `web` or `api`, and it prices the agent.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Agent {
    pub id: Option<String>,
    pub name: Option<String>,
    /// The product kind, `lp` for every agent today. Each kind's actions and
    /// figures are listed in [`crate::Client::registry`].
    pub kind: Option<String>,
    pub wallet_address: Option<String>,
    /// `meteora_dlmm`, `meteora_damm_v2`, `orca`, `ponk_clouds` or `raydium`
    /// on Solana; an EVM venue id ([`crate::evm::EVM_VENUES`]) on an EVM chain.
    pub dex: Option<String>,
    /// Always present: `solana`, `ethereum`, `arbitrum`, `base`, `bsc` or
    /// `robinhood`. On an EVM agent `pool_address` and `position_address` are
    /// CAIP ids ([`crate::evm`]), `wallet_address` is still the owner's Solana
    /// login wallet (the account; the agent's own EVM address is on
    /// [`AgentWallet`]), `wallet_source` is `managed` and `mode` is `auto`.
    pub chain: Option<String>,
    /// `None` for an entry agent that has not yet screened and bound a pool.
    pub pool_address: Option<String>,
    pub position_address: Option<String>,
    pub status: Option<String>,
    pub strategy: Option<String>,
    pub dry_run: Option<bool>,
    /// Strategy-specific configuration, exactly as stored.
    pub config: Option<serde_json::Value>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    /// `manual` or `auto`.
    pub mode: Option<String>,
    pub wallet_source: Option<String>,
    pub origin: Option<String>,
    /// The performance fee this agent's managed skim actually charges, in
    /// basis points, before any $PONK holder discount. Zero for a
    /// non-managed agent, which pays a per-action platform fee instead.
    pub managed_fee_bps: Option<u16>,
    /// The one-time activation fee the agent's FIRST open pays, in basis
    /// points of that open's capital. Zero for a non-managed agent. An agent a
    /// key created carries the API rates here and in `managed_fee_bps`.
    pub activation_fee_bps: Option<u16>,
    /// The exit fee on what the agent sends its owner once it has opened a
    /// position, in basis points of the amount withdrawn, before the $PONK
    /// holder rate, on agents created in the app and through the API alike.
    /// Zero for a non-managed agent. An agent that never opened a position
    /// pays nothing whatever this says.
    pub exit_fee_bps: Option<u16>,
    /// What the agent is WAITING on (funds, or an authorization), when an
    /// action was refused for a reason only an external event can change.
    /// `kind`, `reason`, `since` and the funding target, as the runtime
    /// recorded them. `None` when it is not waiting.
    pub waiting: Option<serde_json::Value>,
    /// Set only on the CREATE response: the deploy gate's sentence when the
    /// pool looks thin, quiet, young or unsettled for this band. It is advice,
    /// never a refusal: the agent was created and will open either way, so
    /// show this line to whoever asked for the agent.
    pub pool_warning: Option<String>,
}

/// Live value, PnL and fees for one agent.
///
/// The canonical decomposition is Total = Price + Fee: `pnl_usd` is the total,
/// `price_pnl_usd` the principal leg and `fee_pnl_usd` the yield leg of the
/// CURRENT position. `fees_earned_lifetime_usd` spans every position the agent
/// has run on its pool, so it does not reset when the agent recenters.
///
/// On an EVM agent every dollar figure is USD from the agent's own priced
/// chain read, and one the runtime does not record is `None`. `pnl_usd` is
/// position value plus unclaimed fees minus the capital put in
/// (`cost_basis_usd`, also `deposits_usd`): the value at the open plus every
/// later top-up. `pnl_pct` and `drawdown_pct` are FRACTIONS there too.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentPerformance {
    pub current_value_usd: Option<String>,
    pub cost_basis_usd: Option<String>,
    pub pnl_usd: Option<String>,
    /// PnL as a fraction of cost basis, so `0.123` is +12.3%.
    pub pnl_pct: Option<f64>,
    pub peak_value_usd: Option<String>,
    /// Drawdown from peak as a fraction in 0..1, zero when at or above peak.
    pub drawdown_pct: Option<f64>,
    pub fees_claimed_usd: Option<String>,
    pub platform_fees_paid_usd: Option<String>,
    /// True when the platform-fee total includes a row priced later rather
    /// than at confirm time, so it should be labelled an estimate.
    pub platform_fees_paid_is_estimate: Option<bool>,
    /// Confirmed claim rows, so a null USD total is never read as zero claims.
    pub fees_claim_count: Option<i64>,
    pub agent_realized_fees_usd: Option<String>,
    /// Realized, already-claimed fee dollars. Deliberately NOT summed into
    /// `pnl_usd`: for a managed agent the live value already contains them.
    pub realized_fees_usd: Option<String>,
    pub has_position: Option<bool>,
    pub wallet_source: Option<String>,
    pub status: Option<String>,
    pub updated_at: Option<String>,
    pub fees_earned_usd: Option<String>,
    /// Unclaimed fees accruing in the open position. Fees accrue before a
    /// claim, so this is the honest answer to "nothing has been claimed yet".
    pub fees_unclaimed_usd: Option<String>,
    pub deposits_usd: Option<String>,
    pub withdrawals_usd: Option<String>,
    pub price_pnl_usd: Option<String>,
    pub fee_pnl_usd: Option<String>,
    pub fees_earned_lifetime_usd: Option<String>,
    pub fees_claimed_lifetime_usd: Option<String>,
    pub fees_unclaimed_lifetime_usd: Option<String>,
    /// How many positions the lifetime aggregation spans, zero when unknown.
    pub positions_count: Option<i64>,
    /// Impermanent loss against HODL. `None` when the deposited composition is
    /// not available, never fabricated.
    pub il_usd: Option<String>,
    /// `meteora_datapi` (Meteora's own figures) or `oracle_estimate` (ponk's
    /// on-chain valuation).
    pub pnl_source: Option<String>,
    /// The agent's chain, on an EVM agent's view.
    pub chain: Option<String>,
    /// Position value plus unclaimed fees against holding the opening tokens.
    pub vs_hodl_usd: Option<String>,
    pub hodl_value_usd: Option<String>,
    /// How `pnl_usd` is counted on an EVM agent, in a sentence.
    pub pnl_note: Option<String>,
    /// CAKE or AERO on an EVM agent; on a Solana agent (Meteora DLMM,
    /// Meteora DAMM v2, Orca, Raydium) the pending, claimed and fee-booked
    /// block per reward mint. `None` on a venue with no farm.
    pub farm_rewards: Option<FarmRewards>,
    /// The one sentence that says why the live dollar figures are `None`
    /// when they are: no wallet yet, the chain could not be read, no
    /// position, a token with no price.
    pub figures_unavailable: Option<String>,
    /// Solana: farming rewards the open position is owed, USD (the sum of
    /// `rewards[].usd`). `None` when none is owed or one has no price. In
    /// none of the fee, value or PnL figures.
    pub rewards_claimable_usd: Option<String>,
    /// Solana: one line per farming reward token the open position is owed.
    pub rewards: Vec<RewardLine>,
    /// Fees earned over the vs-HODL span.
    pub vs_hodl_fees_usd: Option<String>,
    /// Divergence against holding over the vs-HODL span.
    pub vs_hodl_il_usd: Option<String>,
    /// The span the vs-HODL figures cover: `current_position`.
    pub vs_hodl_scope: Option<String>,
    /// RFC 3339 open time of that span.
    pub vs_hodl_since: Option<String>,
    /// Why `vs_hodl_usd` is `None`: `venue`, `no_position`, `not_indexed`,
    /// `unpriced`, `fees_unreported`, `inconsistent`, `no_baseline` or
    /// `capital_moved`.
    pub vs_hodl_unavailable: Option<String>,
}

/// Farming rewards on an agent or position.
///
/// On an EVM agent or position: CAKE or AERO. `pending_amount` is whole
/// tokens as a decimal string; `pending_usd` and `harvested_usd` are USD
/// strings.
///
/// On a Solana agent: `pending_usd` with `pending_unavailable` (`no_position`,
/// `none_owed`, `unpriced`, `read_failed`) when it is `None`, `claimed_usd`
/// with `claimed_unavailable` (`none_claimed`, `unpriced`, `read_failed`),
/// `fee_booked_usd` (the farming reward fee booked on those claims) and
/// `mints`, one [`FarmRewardMint`] per reward mint.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FarmRewards {
    pub token: Option<String>,
    pub pending_amount: Option<String>,
    pub pending_usd: Option<String>,
    pub harvested_usd: Option<String>,
    pub staked: Option<bool>,
    /// A number in PERCENT (8.2 is 8.2%), paid in `token` on top of swap
    /// fees. `None` when the farm is not live or it cannot be computed.
    pub apr_pct: Option<f64>,
    /// What `apr_pct` is the APR of. `position`: the agent's position is
    /// staked on a concentrated venue and the figure is the position's own
    /// rate at this instant, exactly 0 while it is out of range. `pool`: the
    /// pool's figure ([`EvmFarm::apr_pct`]).
    pub apr_basis: Option<String>,
    pub pending_unavailable: Option<String>,
    pub claimed_usd: Option<String>,
    pub claimed_unavailable: Option<String>,
    pub fee_booked_usd: Option<String>,
    pub mints: Vec<FarmRewardMint>,
}

/// One reward mint of a Solana agent's [`FarmRewards`]. Amounts are whole
/// tokens, USD figures USD strings; `None` is unknown, never zero.
/// `claimed_amount_unavailable` is `fee_converted_to_sol` when a claim's fee
/// was settled in SOL and the reward amount is no longer on the ledger.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FarmRewardMint {
    pub mint: Option<String>,
    pub pending_amount: Option<String>,
    pub pending_usd: Option<String>,
    pub claimed_amount: Option<String>,
    pub claimed_amount_unavailable: Option<String>,
    pub claimed_usd: Option<String>,
    pub fee_booked_amount: Option<String>,
    pub fee_booked_usd: Option<String>,
    pub claims: Option<i64>,
}

/// One farming reward token an open Solana position is owed. `usd` is `None`
/// when the mint has no price.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RewardLine {
    pub mint: Option<String>,
    pub amount: Option<String>,
    pub usd: Option<String>,
}

/// One bin's slice of a position's liquidity.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BinShare {
    pub bin_id: Option<i32>,
    /// This bin's liquidity as a fraction of the position's largest bin, so it
    /// plots directly as a bar height.
    pub weight: Option<f64>,
    pub is_active: Option<bool>,
    pub in_target_range: Option<bool>,
}

/// The agent's live on-chain range.
///
/// The `lower_bin_id` / `upper_bin_id` / `active_bin_id` triple is the ACTUAL
/// on-chain state; the `target_*` fields are the strategy's intent and are
/// `None` when no target has been recorded. Units are bins on Meteora and Ponk
/// Clouds, ticks on Orca, which is what `dex` is for.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentPosition {
    pub position_address: Option<String>,
    pub lower_bin_id: Option<i32>,
    pub upper_bin_id: Option<i32>,
    pub active_bin_id: Option<i32>,
    pub in_range: Option<bool>,
    /// When the position first went out of range, RFC 3339. `None` while in
    /// range, so a timer can be rendered without inventing a start time.
    pub out_of_range_since: Option<String>,
    pub distance_from_active_bin: Option<i32>,
    pub lower_price: Option<String>,
    pub upper_price: Option<String>,
    pub current_price: Option<String>,
    /// Half-band as a fraction, so `0.007` is +-0.70%.
    pub band_pct: Option<f64>,
    /// Where the current price sits within the range, clamped 0..1.
    pub price_position_pct: Option<f64>,
    pub target_lower_bin_id: Option<i32>,
    pub target_upper_bin_id: Option<i32>,
    pub target_lower_price: Option<String>,
    pub target_upper_price: Option<String>,
    /// `decision` (a recorded rebalance or open target) or `config` (derived
    /// from the configured width around the active bin).
    pub target_source: Option<String>,
    /// `up` or `down` for an asymmetric one-sided recovery target.
    pub recovery_direction: Option<String>,
    pub is_full_range: Option<bool>,
    pub dex: Option<String>,
    /// Real per-bin liquidity of this position. Empty on venues that do not
    /// surface it, never fabricated.
    pub bins: Vec<BinShare>,
    /// Recently observed pool prices, oldest first, in the same units as
    /// `current_price`. Process-local: empty after an API restart or before
    /// the agent's first tick. Every entry is a real observed price.
    pub price_samples: Vec<f64>,
    pub fees_unclaimed_usd: Option<String>,
    /// On an EVM range venue the three bin ids above are TICKS and this is
    /// the tick spacing; `None` on a full-range venue, where `is_full_range`
    /// is true and the ticks and prices are `None` too.
    pub bin_step: Option<i32>,
    /// The agent's chain, on an EVM agent's view.
    pub chain: Option<String>,
    /// Whether the position is staked for farm rewards.
    pub staked: Option<bool>,
}

/// The isolated wallet an autonomous agent owns.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentWallet {
    pub pubkey: Option<String>,
    pub status: Option<String>,
    pub lamports: Option<u64>,
    /// `lamports` rendered as SOL, for display.
    pub sol: Option<f64>,
    /// The native-SOL reserve the executor always holds back. A wallet at or
    /// below this cannot deploy, which is why an underfunded agent sits idle.
    pub min_open_lamports: Option<u64>,
    /// Clears that floor and leaves enough to open a small position.
    pub recommended_open_lamports: Option<u64>,
    /// `per_agent` for the agent's own wallet, `shared` for the legacy
    /// per-user wallet.
    pub scope: Option<String>,
    /// Native SOL a withdraw would actually send right now.
    pub withdrawable_lamports: Option<u64>,
    /// Token accounts holding a balance a sweep would move. `None` when the
    /// read failed: treat tokens as unknown then, never as zero.
    pub token_accounts_with_value: Option<u64>,
    /// EVM agents only, from here down; the Solana fields above are then
    /// `None`. The agent's own address on `chain`, EIP-55: the owner sends
    /// the gas coin there from a wallet they already hold on that chain.
    /// Nothing is bridged.
    pub address: Option<String>,
    pub chain: Option<String>,
    /// `ETH`, or `BNB` on BNB Chain.
    pub native_symbol: Option<String>,
    /// The gas coin balance, WEI as a decimal string.
    pub balance_wei: Option<String>,
    /// Gas always kept back to exit, wei.
    pub reserve_wei: Option<String>,
    /// What the first open needs, wei: the reserve plus the measured gas of
    /// the open at the live fee, before the amount to deploy.
    pub min_open_wei: Option<String>,
    /// The balance above the reserve, wei.
    pub withdrawable_wei: Option<String>,
    /// USD, a decimal string.
    pub balance_usd: Option<String>,
    /// The gas coin's price in USD, a decimal string.
    pub native_usd: Option<String>,
    /// The one address withdrawals and exits pay, EIP-55, set by the mandate.
    /// `None` until one is granted.
    pub withdrawal_address: Option<String>,
    /// `active`, `revoked`, `expired`, or `None` with no mandate yet. The
    /// mandate is signed by the owner's own wallets on ponk.exchange
    /// ([`crate::evm::fund_link`]); this crate offers no signer.
    pub mandate_status: Option<String>,
}

impl AgentWallet {
    /// True for the wallet of an agent on an EVM chain.
    pub fn is_evm(&self) -> bool {
        self.address.is_some() && self.pubkey.is_none()
    }
}

/// A token amount in base units, with the mint's decimals.
///
/// The server sends `raw` as a number on a Solana row and as a decimal
/// string on an EVM row, where wei amounts do not fit a JSON number. Both
/// decode here.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TokenAmount {
    #[serde(deserialize_with = "de_u128_number_or_string")]
    pub raw: Option<u128>,
    pub decimals: Option<u8>,
}

/// `12345`, `"12345"` or `null`, as a `u128`. Anything else is a decode error
/// naming what arrived, never a silent zero.
fn de_u128_number_or_string<'de, D>(deserializer: D) -> Result<Option<u128>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    match Option::<serde_json::Value>::deserialize(deserializer)? {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Number(n)) => n
            .as_u64()
            .map(|v| Some(u128::from(v)))
            .ok_or_else(|| D::Error::custom(format!("a base unit amount is a whole number, got {n}"))),
        Some(serde_json::Value::String(text)) => text
            .parse::<u128>()
            .map(Some)
            .map_err(|_| D::Error::custom(format!("a base unit amount is a whole number, got \"{text}\""))),
        Some(other) => Err(D::Error::custom(format!("a base unit amount is a whole number, got {other}"))),
    }
}

impl TokenAmount {
    /// Whole-token amount for display. `None` when either part is missing.
    ///
    /// `f64` loses precision on large amounts. Use `raw` and `decimals` for
    /// anything that has to be exact.
    pub fn to_f64(&self) -> Option<f64> {
        let raw = self.raw?;
        let decimals = self.decimals?;
        Some(raw as f64 / 10f64.powi(i32::from(decimals)))
    }
}

/// One LP position held by the key's wallet, agent-managed or not.
///
/// `claimable_fees_usd` is only the currently unclaimed slice sitting on the
/// position. `fee_pnl_usd` is LIFETIME fees earned, claimed plus unclaimed.
/// They are different numbers and must not be added together.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Position {
    pub id: Option<String>,
    pub dex: Option<String>,
    pub wallet_address: Option<String>,
    pub pool_address: Option<String>,
    pub position_address: Option<String>,
    pub token_x_amount: Option<String>,
    pub token_y_amount: Option<String>,
    pub token_x_decimals: Option<u8>,
    pub token_y_decimals: Option<u8>,
    pub liquidity: Option<String>,
    pub lower_bin_id: Option<i32>,
    pub upper_bin_id: Option<i32>,
    pub active_bin_id: Option<i32>,
    pub in_range: Option<bool>,
    pub distance_from_active_bin: Option<i32>,
    pub fees_claimable_x: Option<TokenAmount>,
    pub fees_claimable_y: Option<TokenAmount>,
    /// Live-priced principal value. `None` when no leg could be priced.
    pub value_usd: Option<String>,
    pub updated_at: Option<String>,
    pub cost_basis_usd: Option<f64>,
    /// True when the cost basis is only a first-observation stamp, because
    /// ponk did not open this position. Lifetime PnL then stays `None` rather
    /// than asserting a gain.
    pub cost_basis_estimated: Option<bool>,
    pub claimed_fees_usd: Option<f64>,
    pub pnl_usd: Option<f64>,
    pub pnl_pct: Option<f64>,
    pub price_pnl_usd: Option<f64>,
    pub fee_pnl_usd: Option<f64>,
    pub claimable_fees_usd: Option<f64>,
    pub rewards_claimable_usd: Option<f64>,
    pub il_usd: Option<f64>,
    pub pnl_source: Option<String>,
    /// True when this row's PnL is a value-weighted share of a multi-position
    /// pool's lifetime figure rather than an independently measured one.
    pub pnl_pool_share: Option<bool>,
    pub fee_apr_pct: Option<f64>,
    pub fees_usd_per_day: Option<f64>,
    pub pool_fee_pct: Option<f64>,
    pub lower_price: Option<String>,
    pub upper_price: Option<String>,
    pub current_price: Option<String>,
    pub band_pct: Option<f64>,
    pub price_position_pct: Option<f64>,
    /// Set only when this position belongs to one of your own autonomous
    /// agents.
    pub agent_id: Option<String>,
    pub agent_name: Option<String>,
    /// On every row: `solana`, or the EVM chain of an EVM agent's position.
    /// On an EVM row `id` and `position_address` are the position's CAIP id,
    /// `wallet_address` the agent's address, the bin ids TICKS, and `pnl_pct`
    /// PERCENT (2.0 is 2%) as on a Solana row of this list.
    pub chain: Option<String>,
    /// Token ids (`eip155:<chainId>:0x...`) of token0 and token1, EVM rows.
    pub token_x: Option<String>,
    pub token_y: Option<String>,
    /// Tick spacing on an EVM row; `None` on a full-range venue.
    pub bin_step: Option<i32>,
    pub is_full_range: Option<bool>,
    /// The capital put in, USD.
    pub deposited_usd: Option<f64>,
    pub fees_earned_usd: Option<f64>,
    pub farm_rewards: Option<FarmRewards>,
    /// Pending plus harvested farm rewards, USD.
    pub farm_rewards_usd: Option<f64>,
    pub staked: Option<bool>,
    pub vs_hodl_usd: Option<f64>,
    pub figures_unavailable: Option<String>,
}

/// One thing an agent did, or decided not to do.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ActionLog {
    pub id: Option<String>,
    pub agent_id: Option<String>,
    pub agent_name: Option<String>,
    pub action_type: Option<String>,
    pub status: Option<String>,
    /// Present once a transaction landed, which is what makes a row verifiable
    /// on a block explorer. A dry-run agent logs decisions here with none.
    pub tx_signature: Option<String>,
    pub error_message: Option<String>,
    pub decision_reason: Option<String>,
    pub created_at: Option<String>,
    pub completed_at: Option<String>,
    pub pnl_delta_usd: Option<String>,
    pub pnl_cumulative_usd: Option<String>,
}

/// One mint's leg of a claim payout.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ClaimPayoutToken {
    pub mint: Option<String>,
    /// Base units, as a string: a u64 of lamports exceeds what a JSON number
    /// can carry safely, and rounding a fund figure is not acceptable.
    pub amount: Option<String>,
    pub decimals: Option<u8>,
}

/// What a claim actually paid out to the owner's wallet.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ClaimPayout {
    /// Resolved by the server, never named by the request.
    pub destination: Option<String>,
    /// One per landed payout transaction: the SOL leg and each token leg are
    /// sent independently, so a partial payout reports what it moved.
    pub signatures: Vec<String>,
    pub sol_lamports: Option<String>,
    /// A list, not one summed amount: a stable/stable pool pays two different
    /// mints and one figure would be a balance of nothing.
    pub tokens: Vec<ClaimPayoutToken>,
}

/// The receipt for one executed action, such as a compound.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ActionReceipt {
    pub action_id: Option<String>,
    pub signature: Option<String>,
    /// The transaction outcome.
    pub status: Option<String>,
    /// The recorded action's own state.
    pub action_status: Option<String>,
    pub compute_units_consumed: Option<u64>,
    pub error_message: Option<String>,
    pub risk_approved: Option<bool>,
    pub risk_failed_checks: Vec<String>,
    /// `None` whenever nothing moved, which means the funds are still in the
    /// agent wallet. It must never be read as a payout that happened.
    pub payout: Option<ClaimPayout>,
}

/// The frozen final figures for an agent that has just exited.
///
/// Captured at exit time, because once the position is closed the live view of
/// it is empty.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ExitSnapshot {
    pub agent_id: Option<String>,
    pub pnl_usd: Option<f64>,
    pub pnl_pct: Option<f64>,
    pub fees_lifetime_usd: Option<f64>,
    pub il_usd: Option<f64>,
    pub capital_usd: Option<f64>,
    pub swap_fee_bps: Option<i32>,
    pub bin_step: Option<i32>,
    pub venue: Option<String>,
    pub referral_code: Option<String>,
    pub opened_at: Option<String>,
    pub closed_at: Option<String>,
    pub exit_signature: Option<String>,
}

/// The result of a withdraw or an exit.
///
/// `destination` is server-locked to the wallet that owns the agent: there is
/// no destination parameter and there cannot be one.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Withdrawal {
    pub signature: Option<String>,
    pub lamports: Option<u64>,
    pub destination: Option<String>,
    pub source: Option<String>,
    /// Present only on an exit that closed a live managed position.
    pub pnl: Option<ExitSnapshot>,
    /// EVM agents only, from here down. Funds go only to the mandate's
    /// proven withdrawal address on the same chain, and these carry what
    /// THIS call sent, from the sweep's own receipts. Every transaction hash
    /// of the run, in order; `signature` is the last, `None` when nothing
    /// was sent.
    pub tx_hashes: Vec<String>,
    /// The gas coin that landed, WEI as a decimal string. `"0"` when only
    /// tokens were sent, `None` when nothing was.
    pub amount_wei: Option<String>,
    /// One entry per transfer that landed at the withdrawal address.
    pub received: Vec<EvmReceived>,
    pub chain: Option<String>,
    /// `completed`, or `incomplete` while something has not landed and the
    /// agent keeps retrying it by itself. Calling again is safe and never
    /// pays twice.
    pub status: Option<String>,
    /// What happened, in plain words.
    pub sentence: Option<String>,
    /// THE EXIT FEE. A withdrawal or an exit from an agent that has opened a
    /// position pays 1% of what leaves (0.5% for a wallet holding 1,000,000
    /// PONK), taken in kind and sent to the treasury in the same run. On an
    /// EVM agent these are the legs it took, one per asset, base units: what
    /// the owner did NOT receive. Empty when no exit fee was taken.
    pub exit_fees: Vec<EvmReceived>,
    /// The exit fee rate the call ran under, basis points of what left;
    /// `None` when it took none.
    pub exit_fee_bps: Option<u16>,
}

/// One transfer that landed at the withdrawal address.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct EvmReceived {
    /// Token id (`eip155:<chainId>:0x...`); the zero address is the gas coin.
    pub token: Option<String>,
    /// BASE UNITS, a decimal string. [`crate::Client::evm_token`] gives a
    /// token's decimals and symbol.
    pub amount: Option<String>,
    pub tx_hash: Option<String>,
}

/// The custody mandate an autonomous agent is signing under.
///
/// Read from the stored, signed scope, so it is what the owner actually
/// signed, not a default. The mandate expires on a clock and nothing on chain
/// records the moment it lapses: an agent whose mandate expired keeps ticking
/// but every signature it asks for is denied, which looks exactly like an
/// agent with nothing to do. `status` and `seconds_remaining` are how you tell
/// the two apart.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Mandate {
    pub mandate_id: Option<String>,
    /// `active` while it can still sign, `expired` once the clock has passed
    /// `expires_at`. Computed by the server at request time.
    pub status: Option<String>,
    /// RFC 3339.
    pub expires_at: Option<String>,
    /// RFC 3339.
    pub granted_at: Option<String>,
    /// Signed: negative once the mandate has lapsed.
    pub seconds_remaining: Option<i64>,
    /// The signed scope, verbatim, for example `claim_fees`.
    pub actions: Vec<String>,
    /// `None` means no per-action USD ceiling, not a ceiling of zero.
    pub max_action_value_usd: Option<u64>,
    pub max_daily_transactions: Option<u32>,
    pub max_slippage_bps: Option<u16>,
    pub pool_allowlist: Vec<String>,
    /// The address every withdrawal is locked to.
    pub withdrawal_address: Option<String>,
    /// The chain the mandate covers, on an EVM agent's mandate.
    pub chain: Option<String>,
}

/// The agent's custody state after a `set_autonomous` call, read back from
/// its row rather than assumed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AutonomousView {
    pub agent_id: Option<String>,
    /// `managed` once autonomous, `external` once turned off.
    pub wallet_source: Option<String>,
    /// `auto` or `manual`.
    pub mode: Option<String>,
    pub managed_wallet: Option<String>,
    pub mandate_id: Option<String>,
    /// The address every withdrawal is locked to.
    pub withdrawal_locked_to: Option<String>,
    /// The agent's lifecycle status after the call. `managed` plus `auto` does
    /// not by itself mean a loop is running: an agent a previous exit left
    /// `stopped` is autonomous and still needs [`resume_agent`].
    ///
    /// [`resume_agent`]: crate::Client::resume_agent
    pub status: Option<String>,
    /// Whether the agent simulates instead of executing after the call.
    /// Enabling autonomy through `/v1` always sets this to `false`.
    pub dry_run: Option<bool>,
}

/// What opening a Meteora DLMM range of a given width costs up front.
///
/// Rent for the position account comes back when the position closes. Rent
/// for bin arrays this wallet would have to create does not, because closing
/// one requires every LP in it to have left. Bin arrays that already exist on
/// chain cost nothing, which is why an established pool quotes lower than a
/// cold one.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RangeCostQuote {
    pub pool_address: Option<String>,
    pub dex: Option<String>,
    pub bin_step: Option<u16>,
    pub active_bin_id: Option<i32>,
    /// What was asked for, before the venue clamp.
    pub requested_bins: Option<u32>,
    /// What one position will actually hold.
    pub total_bins: Option<u32>,
    /// The venue's ceiling on one position.
    pub max_total_bins: Option<u32>,
    /// True when `total_bins < requested_bins`.
    pub clamped: Option<bool>,
    pub lower_bin_id: Option<i32>,
    pub upper_bin_id: Option<i32>,
    /// Distance of the lower edge from the current price, in percent.
    /// Negative.
    pub down_pct: Option<f64>,
    /// Distance of the upper edge from the current price, in percent.
    pub up_pct: Option<f64>,
    /// Refundable on close.
    pub position_rent_lamports: Option<u64>,
    pub bin_arrays_total: Option<u32>,
    pub bin_arrays_existing: Option<u32>,
    pub bin_arrays_missing: Option<u32>,
    /// Treat as not refundable.
    pub bin_array_rent_lamports: Option<u64>,
    /// `probed` when every bin array was read on chain. `unavailable` when
    /// the read failed, in which case `bin_arrays_existing` is 0 by assumption
    /// and the figures are the cold-pool worst case.
    pub bin_array_probe: Option<String>,
    /// `increase_position_length` transactions needed to reach `total_bins`.
    pub resize_tx_count: Option<u32>,
    /// Signature fees for the open plus every resize.
    pub tx_fee_lamports: Option<u64>,
    /// Everything the wallet must hold before the open can start.
    pub total_upfront_lamports: Option<u64>,
    pub refundable_lamports: Option<u64>,
    pub non_refundable_lamports: Option<u64>,
}

/// The body of `POST /v1/agents`.
///
/// `wallet_address` must be the key's own wallet; anything else is rejected as
/// a cross-account attempt. `config` is validated against `strategy`, so a
/// mismatched shape comes back as a field-precise 400 rather than a broken
/// agent.
#[derive(Debug, Clone, Default, Serialize)]
pub struct NewAgent {
    pub name: String,
    pub wallet_address: String,
    /// `meteora_dlmm`, `meteora_damm_v2`, `orca`, `ponk_clouds` or `raydium`.
    /// A Meteora DAMM v2 position is a share of the pool with no range, so
    /// only `monitor_only` and `fee_collector` run there. Autonomy is offered
    /// there: a `fee_collector` created with no `position_address` opens its
    /// own share of the pool from its agent wallet once it is funded and
    /// autonomous; an agent that is not autonomous needs a position you hold.
    /// An `entry_agent`
    /// (Degen Mode in the app) discovers its pool by screening, which works
    /// only on `meteora_dlmm`, and its config may carry a bin step filter,
    /// `min_bin_step` and `max_bin_step` (each 1 to 1000).
    pub dex: String,
    pub strategy: String,
    /// Strategy-specific configuration, matching the declared `strategy`.
    pub config: serde_json::Value,
    /// Required by every managing strategy. An `entry_agent` starts poolless
    /// and binds a pool by screening, so for it this and `position_address`
    /// are ignored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_address: Option<String>,
    /// Left unset, `/v1` creates a LIVE agent (`dry_run = false`). Set
    /// `Some(true)` to simulate: a dry-run agent runs its whole strategy loop
    /// and logs every decision without sending a transaction. This is the
    /// opposite of the session route `POST /agents`, which defaults to dry
    /// run; `/v1` defaults to live on purpose, and refuses a non-boolean
    /// `dry_run` with a 400.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry_run: Option<bool>,
    /// The chain of an agent on an EVM chain: `ethereum`, `arbitrum`, `base`,
    /// `bsc`, `robinhood` or `elysium`. It must be a chain `dex` runs on and the chain
    /// in `pool_address`. Leave unset for a Solana agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain: Option<String>,
    /// EVM agents only: the address you intend withdrawals to go to, EIP-55
    /// mixed case. It is a hint; the mandate you sign is what binds it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdrawal_address: Option<String>,
}

impl NewAgent {
    /// A range agent on a concentrated EVM venue (Uniswap v3 and v4,
    /// PancakeSwap v3 and Infinity CL, Aerodrome Slipstream).
    ///
    /// `wallet_address` is still your Solana login wallet: it is the account
    /// the key belongs to. `pool_address` is the pool's CAIP id on `chain`
    /// ([`EvmPool::address`]). `down_pct` and `up_pct` are how far the range
    /// reaches below and above the price, as FRACTIONS: 0.05 is 5%. One side
    /// at 0 is a one-sided range. [`NewAgent::shape`] sets a liquidity shape.
    /// The strategy is `bin_rebalancer` with the config
    /// [`crate::evm::range_config`] builds; set `strategy` and `config`
    /// yourself for another one. The agent opens its own position.
    #[allow(clippy::too_many_arguments)]
    pub fn evm_range(
        name: impl Into<String>,
        wallet_address: impl Into<String>,
        chain: impl Into<String>,
        dex: impl Into<String>,
        pool_address: impl Into<String>,
        down_pct: f64,
        up_pct: f64,
    ) -> Result<Self, crate::evm::EvmError> {
        let config = crate::evm::range_config(down_pct, up_pct, "bin_rebalancer", None)?;
        let mut agent = Self::new(name, wallet_address, dex, "bin_rebalancer", config);
        agent.pool_address = Some(pool_address.into());
        agent.chain = Some(chain.into());
        Ok(agent)
    }

    /// A compound and hold agent on a full-range EVM venue (`uniswap_v2`,
    /// `pancakeswap_v2`, `aerodrome_classic`): strategy `fee_collector`, no
    /// range.
    pub fn evm_full_range(
        name: impl Into<String>,
        wallet_address: impl Into<String>,
        chain: impl Into<String>,
        dex: impl Into<String>,
        pool_address: impl Into<String>,
    ) -> Self {
        let mut agent = Self::new(
            name,
            wallet_address,
            dex,
            "fee_collector",
            crate::evm::full_range_config(None),
        );
        agent.pool_address = Some(pool_address.into());
        agent.chain = Some(chain.into());
        agent
    }

    pub fn chain(mut self, chain: impl Into<String>) -> Self {
        self.chain = Some(chain.into());
        self
    }

    /// Stake the position for farm rewards (`config.evm.stake`): CAKE on
    /// `pancakeswap_v3`, AERO on Aerodrome. On Aerodrome a staked position
    /// earns AERO INSTEAD of swap fees, so choose it knowingly.
    pub fn stake(mut self, stake: bool) -> Self {
        if !self.config.is_object() {
            self.config = serde_json::json!({});
        }
        match self.config.get_mut("evm").and_then(|e| e.as_object_mut()) {
            Some(evm) => {
                evm.insert("stake".into(), stake.into());
            }
            None => self.config["evm"] = serde_json::json!({ "stake": stake }),
        }
        self
    }

    pub fn withdrawal_address(mut self, address: impl Into<String>) -> Self {
        self.withdrawal_address = Some(address.into());
        self
    }

    /// The liquidity shape, on a range venue: `spot` (one even range, the
    /// default), `curve` (heaviest at the price), `bid_ask` (heaviest at the
    /// edges) or `spot_bid_ask` (half of each), written to the config as
    /// `liquidity_shape` ([`crate::evm::with_shape`]). On a venue in
    /// [`crate::evm::SHAPE_VENUES`] a shape other than Spot opens as several
    /// ranges managed as one position, `"auto"` of them unless
    /// [`NewAgent::shape_ranges`] says otherwise; on any other range venue
    /// the agent keeps the shape and opens one range. A full-range venue
    /// takes no shape: [`crate::Client::create_evm_agent`] refuses it before
    /// sending.
    pub fn shape(mut self, shape: &str) -> Result<Self, crate::evm::EvmError> {
        let strategy = self.strategy.clone();
        self.config = crate::evm::with_shape(std::mem::take(&mut self.config), Some(shape), None, Some(&strategy))?;
        Ok(self)
    }

    /// How many ranges the shape opens as (`config.evm.shape_ranges`):
    /// [`crate::evm::ShapeRanges::Auto`] (chosen from live gas at the open so
    /// that opening and later closing stays within 3% of the deposit) or 1 to
    /// 7. Only on a venue in [`crate::evm::SHAPE_VENUES`].
    pub fn shape_ranges(mut self, ranges: crate::evm::ShapeRanges) -> Result<Self, crate::evm::EvmError> {
        self.config = crate::evm::with_shape(std::mem::take(&mut self.config), None, Some(ranges), None)?;
        Ok(self)
    }

    /// The five fields every agent needs.
    pub fn new(
        name: impl Into<String>,
        wallet_address: impl Into<String>,
        dex: impl Into<String>,
        strategy: impl Into<String>,
        config: serde_json::Value,
    ) -> Self {
        Self {
            name: name.into(),
            wallet_address: wallet_address.into(),
            dex: dex.into(),
            strategy: strategy.into(),
            config,
            pool_address: None,
            position_address: None,
            dry_run: None,
            chain: None,
            withdrawal_address: None,
        }
    }

    pub fn pool_address(mut self, pool: impl Into<String>) -> Self {
        self.pool_address = Some(pool.into());
        self
    }

    pub fn position_address(mut self, position: impl Into<String>) -> Self {
        self.position_address = Some(position.into());
        self
    }

    pub fn dry_run(mut self, dry_run: bool) -> Self {
        self.dry_run = Some(dry_run);
        self
    }
}

// --------------------------------------------------------------------------
// EVM chains: Ethereum, Arbitrum, Base, BNB Chain, Robinhood Chain (0.15.0)
// --------------------------------------------------------------------------

/// One chain ponk has fixed an id for.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EvmChain {
    /// The chain word every route takes: `solana`, `ethereum`, `arbitrum`,
    /// `base`, `bsc`, `robinhood` or `elysium`.
    pub id: Option<String>,
    pub label: Option<String>,
    pub status: Option<String>,
    /// The EIP-155 chain id. `None` on Solana.
    pub evm_chain_id: Option<u64>,
    /// The gas coin.
    pub native_symbol: Option<String>,
    pub explorer: Option<String>,
    pub l2_kind: Option<String>,
    pub inclusion: Option<String>,
    /// The venue ids that run on this chain.
    pub venues: Vec<String>,
    /// Whether the pool board is answering for this chain right now.
    pub reads_served: Option<bool>,
}

/// [`crate::Client::evm_chains`]: the chain dimension. `read_enabled` false
/// means the EVM pool boards are switched off on this server.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EvmChains {
    pub read_enabled: Option<bool>,
    pub market_sources: Vec<String>,
    pub chains: Vec<EvmChain>,
    pub capabilities: Option<serde_json::Value>,
}

impl EvmChains {
    /// The row for one chain word.
    pub fn chain(&self, id: &str) -> Option<&EvmChain> {
        self.chains.iter().find(|c| c.id.as_deref() == Some(id))
    }
}

/// A token on an EVM chain, as the pool board knows it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EvmToken {
    /// The token id (`eip155:<chainId>:0x...`); the gas coin is the zero
    /// address.
    pub mint: Option<String>,
    pub chain: Option<String>,
    /// The bare address.
    pub address: Option<String>,
    pub symbol: Option<String>,
    pub name: Option<String>,
    pub decimals: Option<u8>,
    pub logo_uri: Option<String>,
    /// USD. `None` when no source ponk stands behind has a price.
    pub price_usd: Option<f64>,
    pub price_source: Option<String>,
    pub price_via: Option<String>,
    #[serde(rename = "change1h")]
    pub change_1h: Option<f64>,
    #[serde(rename = "change24h")]
    pub change_24h: Option<f64>,
    /// On its venue's token list.
    pub verified: Option<bool>,
    pub verification: Option<serde_json::Value>,
    /// Marks a Robinhood Chain stock token.
    pub stock: Option<serde_json::Value>,
    /// Set when this token copies a real token's symbol or name at another
    /// address (a look-alike). Ponk blocks agents on such a pool.
    pub impersonates: Option<Impersonation>,
}

/// The real token a look-alike copies.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Impersonation {
    /// The symbol it copies, as the real token writes it.
    pub symbol: Option<String>,
    /// The real token's contract; the zero address for the native coin.
    pub address: Option<String>,
    /// The real token is the chain's native coin.
    pub native: Option<bool>,
}

/// A USD figure over the board's four windows. A window with no reading is
/// `None`, never zero.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmWindows {
    #[serde(rename = "30m")]
    pub m30: Option<f64>,
    #[serde(rename = "1h")]
    pub h1: Option<f64>,
    #[serde(rename = "4h")]
    pub h4: Option<f64>,
    #[serde(rename = "24h")]
    pub h24: Option<f64>,
}

/// Farm rewards for staked liquidity on a pool.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EvmFarm {
    /// `CAKE` or `AERO`.
    pub token: Option<String>,
    /// Staking there earns the token now.
    pub live: Option<bool>,
    /// Emissions per year in dollars over the dollars staked, a number in
    /// PERCENT, computed from chain reads only. ON A CONCENTRATED POOL
    /// (PancakeSwap v3, Aerodrome Slipstream) it is the rate of a staked
    /// position spread like the whole pool: a tighter range earns more per
    /// dollar while in range and nothing out of it, so it reads lower than
    /// the venue's own headline. On Aerodrome Classic it is the rate of any
    /// staked LP. `None` when the farm is not live or an input could not be
    /// read. An agent's own rate is [`AgentPerformance::farm_rewards`].
    pub apr_pct: Option<f64>,
}

/// The hook of a Uniswap v4 or PancakeSwap Infinity pool. The zero address
/// is a pool with no hook.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EvmHook {
    pub address: Option<String>,
    /// False means an agent on this pool is refused at create.
    pub agent_eligible: Option<bool>,
    pub points: Vec<String>,
    pub policy: Option<serde_json::Value>,
    /// The hook can change what an LP holds.
    pub touches_lp_funds: Option<bool>,
}

/// One pool on an EVM chain's board.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EvmPool {
    pub key: Option<String>,
    /// An EVM venue id ([`crate::evm::EVM_VENUES`]).
    pub dex: Option<String>,
    pub chain: Option<String>,
    /// The CAIP pool id to pass as `pool_address`: `eip155:56:0x...`, or the
    /// four part form for Uniswap v4 and PancakeSwap Infinity CL.
    pub address: Option<String>,
    /// token0.
    pub x: Option<EvmToken>,
    /// token1.
    pub y: Option<EvmToken>,
    /// Tick spacing. `None` on a full-range (v2 style) venue.
    pub bin_step: Option<i32>,
    /// The LP fee tier in PERCENT (0.05 is 0.05%). `None` on a `dynamic_fee`
    /// pool, where a hook sets the fee on each swap.
    pub fee_pct: Option<f64>,
    pub dynamic_fee: Option<bool>,
    /// USD.
    pub tvl: Option<f64>,
    pub tvl_source: Option<String>,
    /// Milliseconds.
    pub created_at: Option<i64>,
    pub launchpad: Option<String>,
    /// USD per window.
    pub volume: Option<EvmWindows>,
    /// LP fees earned, net of the protocol's share, USD per window.
    pub fees: Option<EvmWindows>,
    pub volume_source: Option<String>,
    /// token1 per token0, whole units.
    pub price: Option<f64>,
    pub tick: Option<i32>,
    pub liquidity: Option<String>,
    #[serde(rename = "sqrtPriceX96")]
    pub sqrt_price_x96: Option<String>,
    pub hooks: Option<EvmHook>,
    /// `None` when the pool has no farm.
    pub farm: Option<EvmFarm>,
    /// Plain sentences naming every figure above that is `None` and why.
    pub data_insufficient: Vec<String>,
    /// On Base: the pool's gauge facts (`gauge`, `gaugeLive`, `stakedShare`,
    /// `curve`), on a single pool read.
    pub aerodrome: Option<serde_json::Value>,
}

impl EvmPool {
    /// `USDT/WBNB`, a `?` standing in for a symbol the board does not have.
    pub fn pair(&self) -> String {
        let sym = |t: &Option<EvmToken>| {
            t.as_ref()
                .and_then(|t| t.symbol.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "?".to_string())
        };
        format!("{}/{}", sym(&self.x), sym(&self.y))
    }

    /// The risk flags the ponk.exchange board shows for this row.
    ///
    /// `unverified_token`: a token is not on the venue's token list.
    /// `hook_not_agent_eligible`: the pool has a hook an agent cannot use.
    /// `under_1h_old`: the pool was created under an hour before `now_ms`.
    /// Empty when none applies. These are read off fields the server sent;
    /// the copilot never picks a flagged pool.
    pub fn flags(&self, now_ms: i64) -> Vec<&'static str> {
        let mut out = Vec::new();
        let unverified = |t: &Option<EvmToken>| t.as_ref().is_some_and(|t| t.verified == Some(false));
        if unverified(&self.x) || unverified(&self.y) {
            out.push("unverified_token");
        }
        if let Some(hook) = &self.hooks {
            let has_hook = hook
                .address
                .as_deref()
                .is_some_and(|a| a.trim_start_matches("0x").bytes().any(|b| b != b'0'));
            if has_hook && hook.agent_eligible != Some(true) {
                out.push("hook_not_agent_eligible");
            }
        }
        if let Some(created) = self.created_at.filter(|c| *c > 0) {
            let created = if created < 1_000_000_000_000 { created * 1000 } else { created };
            if now_ms - created < 3_600_000 {
                out.push("under_1h_old");
            }
        }
        out
    }
}

/// How fresh a board is.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EvmBoardStatus {
    /// The last live read failed and the pools are an older snapshot.
    pub stale: Option<bool>,
    pub consecutive_failures: Option<u32>,
    pub last_error: Option<String>,
    pub market_source: Option<String>,
    pub market_sources: Vec<String>,
    pub block_timestamp: Option<u64>,
}

/// One chain's pool board.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EvmBoard {
    pub chain: Option<String>,
    /// When the pools' chain state was read, in milliseconds. 0 means the
    /// server has not finished its first read of the chain, and `pools` is
    /// then empty.
    pub as_of: Option<u64>,
    pub served_at: Option<u64>,
    pub pools: Vec<EvmPool>,
    pub ok: Option<serde_json::Value>,
    pub status: Option<EvmBoardStatus>,
    /// On Base: the gauge facts, joined to the pools by `key`.
    pub aerodrome: Vec<serde_json::Value>,
}

impl EvmBoard {
    /// False until the server has finished its first read of the chain.
    pub fn ready(&self) -> bool {
        self.as_of.is_some_and(|t| t > 0)
    }
}

/// What the first open of an agent costs on an EVM venue.
///
/// Each wei and USD figure is `None` when the chain could not be read, never
/// an estimate.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmOpenCost {
    pub chain: Option<String>,
    pub dex: Option<String>,
    pub pool: Option<String>,
    pub native_symbol: Option<String>,
    /// The measured gas of the first open at the live fee, WEI as a decimal
    /// string.
    pub gas_wei: Option<String>,
    /// USD, a decimal string.
    pub gas_usd: Option<String>,
    /// Always kept back for the exit, wei.
    pub reserve_wei: Option<String>,
    /// `reserve_wei` plus `gas_wei`: the least the agent wallet must hold
    /// before it can open, before the amount to deploy.
    pub min_open_wei: Option<String>,
    /// The gas coin's price in USD, a decimal string.
    pub native_usd: Option<String>,
    /// Basis points of the first open, once. The rate an agent THIS CALLER
    /// creates pays: the API rate with an API key; the keyless public route
    /// states the rate of an agent created on ponk.exchange.
    pub activation_fee_bps: Option<u16>,
    /// Basis points of the fees the agent earns: the API rate with an API
    /// key, the ponk.exchange rate on the public route.
    pub performance_fee_bps: Option<u16>,
    /// The exit fee on what an agent that has opened a position sends its
    /// owner, in basis points of the amount withdrawn, taken in kind, lower
    /// for a wallet holding $PONK when it withdraws, 0 while the fee is
    /// switched off.
    pub exit_fee_bps: Option<u16>,
    /// The rate an exit takes on unclaimed yield: the performance rate when
    /// that switch is on, else 0.
    pub exit_yield_fee_bps: Option<u16>,
    /// The swap fee on an exit's swaps, basis points.
    pub exit_swap_fee_bps: Option<u16>,
    /// Set when the quote asked for a shape ([`crate::OpenCostQuery`]):
    /// `kind`, `label`, `several_ranges`, `ranges` (the count the agent would
    /// open now), `ranges_asked`, `ceiling`, `entry_cost` (per count:
    /// `ranges`, `gas_units`, `usd`, `pct`), `entry_cost_limit_pct`,
    /// `range_pct`, `side`, `width_ticks`, `amount_usd` and `note`.
    pub shape: Option<serde_json::Value>,
}

/// One pool of an EVM plan: one agent once the plan is started.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmPlanLeg {
    pub chain: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub pair: Option<String>,
    pub native_symbol: Option<String>,
    /// What the owner sends to this agent, USD as a decimal string.
    pub fund_usd: Option<String>,
    /// The same in whole coins of the chain.
    pub fund_native: Option<String>,
    /// The same in wei.
    pub fund_native_wei: Option<String>,
    /// What is left to deploy after the wallet keeps its exit reserve and gas.
    pub deploy_usd: Option<String>,
    pub strategy: Option<String>,
    /// The strategy config the agent is created with.
    pub config: Option<serde_json::Value>,
    /// The range either side of the price in PERCENT (5.0 is 5%).
    pub range_pct: Option<f64>,
    /// Percent per DAY over 24 hours.
    pub fee_yield_24h_pct: Option<f64>,
    /// What the pool was ranked on, percent a year: `fee_apr_pct` plus
    /// `farm_apr_pct` where the agent stakes. Income per dollar of pool
    /// liquidity, not a forecast.
    pub ranked_apr_pct: Option<f64>,
    pub fee_apr_pct: Option<f64>,
    pub farm_apr_pct: Option<f64>,
    pub tvl_usd: Option<f64>,
    pub name: Option<String>,
    pub open_gas_usd: Option<String>,
    pub open_gas_native: Option<String>,
    /// Kept in the agent wallet for gas, USD. Part of `fund_usd`.
    pub wallet_floor_usd: Option<String>,
    /// Set only when the sentence named a shape or a one-sided range.
    pub shape: Option<EvmLegShape>,
}

/// The liquidity shape of one plan leg.
///
/// `several_ranges` is true where the venue holds the shape as several
/// ranges managed as one position; `ranges` is the count at the gas read
/// just now (the agent chooses again from live gas when it opens) and
/// `ranges_asked` what the shape asks for on this chain.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmLegShape {
    /// `spot`, `curve` or `bid_ask`.
    pub kind: Option<String>,
    pub label: Option<String>,
    pub ranges: Option<u8>,
    pub ranges_asked: Option<u8>,
    pub several_ranges: Option<bool>,
    /// `below` or `above` for a band on one side of the price.
    pub one_sided: Option<String>,
    /// Gas of opening and later closing `ranges` ranges, USD as a decimal
    /// string. `None` when gas could not be read.
    pub entry_cost_usd: Option<String>,
    /// The same as a percent of what the leg deploys.
    pub entry_cost_pct: Option<f64>,
    /// The share of the deposit that entry cost may take, percent.
    pub entry_cost_limit_pct: Option<f64>,
    /// The shape, the ranges and the cost, in one line.
    pub sentence: Option<String>,
}

/// A pool the planner looked at and left out, with the sentence that says why.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmPlanDropped {
    pub chain: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub pair: Option<String>,
    pub reason: Option<String>,
}

/// What works instead when a chain's share is under its minimum. Never
/// applied by itself.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmPlanAlternative {
    /// `same_pair_on_chain` (the same pair on a cheaper chain; `plan_id` is a
    /// plan already made for it) or `minimum_on_chain` (`plan_sentence` plans
    /// it when sent to [`crate::Client::copilot_evm_plan`]).
    pub kind: Option<String>,
    pub chain: Option<String>,
    pub pair: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    /// What it needs sent, USD.
    pub amount_usd: Option<String>,
    pub sentence: Option<String>,
    pub plan_id: Option<String>,
    pub plan_sentence: Option<String>,
}

/// One chain of an EVM plan: one deposit, funded by the owner on that chain.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmPlanChain {
    pub chain: Option<String>,
    pub native_symbol: Option<String>,
    /// The share of the budget on this chain, USD.
    pub amount_usd: Option<String>,
    /// The same in whole coins of the chain.
    pub amount_native: Option<String>,
    pub legs: Vec<EvmPlanLeg>,
    pub dropped: Vec<EvmPlanDropped>,
    pub notes: Vec<String>,
    /// Set, with no legs, when nothing on this chain could be planned. The
    /// other chains still plan.
    pub refusal: Option<String>,
    /// Whole dollars: the least that plans one pool there at current gas,
    /// when size is the only reason.
    pub minimum_usd: Option<String>,
    pub alternative: Option<EvmPlanAlternative>,
}

/// One agent a started plan created, in leg order.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmPlanAgent {
    /// `None` when `created` is false; `refusal` then says why.
    pub agent_id: Option<String>,
    pub chain: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub pair: Option<String>,
    pub fund_usd: Option<String>,
    /// The amount of the chain's coin to send to the agent's address.
    pub fund_native: Option<String>,
    pub fund_native_wei: Option<String>,
    pub native_symbol: Option<String>,
    pub created: Option<bool>,
    pub refusal: Option<String>,
}

/// A plan made from one sentence that names an EVM chain.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmPlan {
    pub id: Option<String>,
    /// `ready`, `solana_only` (no EVM leg could be planned but the Solana
    /// part was; start answers 422 and `notes[0]` says what to do), `refused`
    /// or `started`.
    pub state: Option<String>,
    pub text: Option<String>,
    /// What was understood.
    pub echo: Option<String>,
    /// `{code, message}` when the plan as a whole is refused.
    pub refusal: Option<serde_json::Value>,
    /// The whole budget in dollars.
    pub total_usd: Option<String>,
    /// Its split, one entry per EVM chain.
    pub funding_by_chain: Vec<EvmPlanChain>,
    pub dropped: Vec<EvmPlanDropped>,
    /// The Solana part of a plan across chains: an ordinary Solana plan with
    /// its own id under `plan`, read and started through
    /// [`crate::Client::copilot_get_plan`] and [`crate::Client::copilot_start`].
    pub solana: Option<serde_json::Value>,
    /// The fee sentence for this caller, from the server's fee model.
    pub fees: Option<String>,
    pub notes: Vec<String>,
    /// Filled by start.
    pub agents: Vec<EvmPlanAgent>,
    /// Filled by start, and never empty after one: the ponk.exchange pages
    /// where the owner signs each agent's mandate and funds it.
    pub sign_urls: Vec<String>,
    /// Filled by start when an agent was created: the copilot fleet these
    /// agents form.
    pub fleet_id: Option<String>,
}

impl EvmPlan {
    /// The EVM chains this plan covers, in order.
    pub fn chains(&self) -> Vec<&str> {
        self.funding_by_chain.iter().filter_map(|c| c.chain.as_deref()).collect()
    }

    /// Every leg across the chains, in order.
    pub fn legs(&self) -> Vec<&EvmPlanLeg> {
        self.funding_by_chain.iter().flat_map(|c| c.legs.iter()).collect()
    }
}

/// One EVM agent the caller owns.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmFleetAgent {
    pub agent_id: Option<String>,
    pub name: Option<String>,
    pub chain: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub position_address: Option<String>,
    pub status: Option<String>,
    pub strategy: Option<String>,
    /// The agent's own address on `chain`. `None` until its wallet exists.
    pub address: Option<String>,
    /// `active`, `expired` or `None` with none.
    pub mandate_status: Option<String>,
    pub mandate_expires_at: Option<String>,
    /// What the agent still needs from its owner: `authorize_and_fund`,
    /// `authorize` (the mandate lapsed: sign again),
    /// `funding_or_waiting_to_open` or `nothing`.
    pub needs: Option<String>,
}

/// [`crate::Client::evm_fleet`]: every EVM agent the caller owns, with the
/// links that fund and authorize the ones still running, 40 agents to a link.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EvmFleet {
    pub agents: Vec<EvmFleetAgent>,
    pub sign_urls: Vec<String>,
    pub fund_page: Option<String>,
}

// ---------------------------------------------------------------------------
// All chains on the boards and trackers (0.16.0)
// ---------------------------------------------------------------------------

/// The week's best agent of the account.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RecapBestAgent {
    pub id: Option<String>,
    pub name: Option<String>,
    /// `solana`, or the EVM chain the agent runs on (then `pool_address` is a
    /// CAIP id).
    pub chain: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub strategy: Option<String>,
    pub pnl_usd: Option<f64>,
}

/// `GET /v1/recap/weekly`: the weekly recap card's figures.
///
/// `pnl_usd` is `None` with no agents and `fees_usd` when any agent's fees
/// are unknown (a partial sum would read as the whole). `rank` is the place
/// among every ranked owner across every chain, `None` when not ranked, and
/// `rank_reason` says why.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WeeklyRecap {
    pub week_start: Option<String>,
    pub week_end: Option<String>,
    /// The week has ended: its figures are final.
    pub complete: Option<bool>,
    /// Agents with marks in the week.
    pub agents: Option<i64>,
    pub pnl_usd: Option<f64>,
    pub fees_usd: Option<f64>,
    pub best_agent: Option<RecapBestAgent>,
    pub rank: Option<i64>,
    /// Owners ranked this week.
    pub ranked: Option<i64>,
    pub rank_reason: Option<String>,
    pub computed_at: Option<String>,
}

/// `GET` and `PATCH /v1/feed-prefs`: the account's saved chain filter, used
/// by every signed-in board and tracker read that names no chains.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FeedPrefs {
    /// The chain ids it covers.
    pub chains: Vec<String>,
    /// True when that is every chain.
    pub all: Option<bool>,
}

/// The chain filter [`crate::Client::set_feed_prefs`] saves: every chain, or
/// only these chain ids. Serialized as `"all"` or the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedChains {
    All,
    Only(Vec<String>),
}

impl Serialize for FeedChains {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            FeedChains::All => serializer.serialize_str("all"),
            FeedChains::Only(ids) => ids.serialize(serializer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_null_usd_field_stays_none() {
        let perf: AgentPerformance =
            serde_json::from_str(r#"{"pnl_usd":null,"current_value_usd":"1234.56"}"#).unwrap();
        assert!(perf.pnl_usd.is_none());
        assert_eq!(perf.current_value_usd.as_deref(), Some("1234.56"));
    }

    #[test]
    fn an_unknown_field_does_not_break_decoding() {
        let agent: Agent =
            serde_json::from_str(r#"{"id":"a","name":"n","brand_new_field":7}"#).unwrap();
        assert_eq!(agent.id.as_deref(), Some("a"));
    }

    #[test]
    fn perks_are_camel_case() {
        let perks: PonkPerks = serde_json::from_str(
            r#"{"mint":"M","thresholdUi":1000000,"holds":false,
                "apiAgentFee":{"baseBps":1500,"holderPercent":13.5}}"#,
        )
        .unwrap();
        assert_eq!(perks.threshold_ui, Some(1_000_000));
        assert_eq!(perks.holds, Some(false));
        assert_eq!(perks.api_agent_fee.unwrap().holder_percent, Some(13.5));
    }

    #[test]
    fn a_pool_price_is_decimal_adjusted() {
        // A SOL(9)/USDC(6) pool at $150: raw is USDC base units per SOL base
        // unit, so the human price is raw * 10 ^ (9 - 6).
        let pool: PoolSnapshot = serde_json::from_str(
            r#"{"current_price":"0.15","token_x_decimals":9,"token_y_decimals":6}"#,
        )
        .unwrap();
        assert_eq!(pool.human_price(), Some(150.0));
    }

    #[test]
    fn a_pool_price_is_none_when_an_input_is_missing() {
        let pool: PoolSnapshot = serde_json::from_str(r#"{"current_price":"0.15"}"#).unwrap();
        assert_eq!(pool.human_price(), None);
    }

    #[test]
    fn a_new_agent_omits_what_was_not_set() {
        let body = NewAgent::new(
            "n",
            "W",
            "meteora_dlmm",
            "bin_rebalancer",
            serde_json::json!({}),
        )
        .pool_address("POOL");
        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(json["pool_address"], "POOL");
        assert!(json.get("dry_run").is_none());
        assert!(json.get("position_address").is_none());
    }

    #[test]
    fn an_unlimited_mandate_ceiling_stays_none() {
        let m: Mandate = serde_json::from_str(
            r#"{"mandate_id":"m","status":"expired","expires_at":"2026-10-01T00:00:00Z",
                "granted_at":"2026-09-01T00:00:00Z","seconds_remaining":-3600,
                "actions":["claim_fees","compound"],"max_action_value_usd":null,
                "max_daily_transactions":50,"max_slippage_bps":100,
                "pool_allowlist":[],"withdrawal_address":"W"}"#,
        )
        .unwrap();
        assert_eq!(m.status.as_deref(), Some("expired"));
        assert_eq!(m.seconds_remaining, Some(-3600));
        assert!(m.max_action_value_usd.is_none());
        assert_eq!(m.actions, vec!["claim_fees", "compound"]);
    }

    #[test]
    fn an_autonomous_view_reports_status_and_dry_run() {
        let v: AutonomousView = serde_json::from_str(
            r#"{"agent_id":"a","wallet_source":"managed","mode":"auto","managed_wallet":"M",
                "mandate_id":"m","withdrawal_locked_to":"W","status":"stopped","dry_run":false}"#,
        )
        .unwrap();
        assert_eq!(v.status.as_deref(), Some("stopped"));
        assert_eq!(v.dry_run, Some(false));
    }

    #[test]
    fn a_range_cost_quote_decodes() {
        let q: RangeCostQuote = serde_json::from_str(
            r#"{"pool_address":"P","dex":"meteora_dlmm","bin_step":10,"active_bin_id":5,
                "requested_bins":2000,"total_bins":1400,"max_total_bins":1400,"clamped":true,
                "lower_bin_id":-695,"upper_bin_id":704,"down_pct":-50.1,"up_pct":101.2,
                "position_rent_lamports":1,"bin_arrays_total":21,"bin_arrays_existing":3,
                "bin_arrays_missing":18,"bin_array_rent_lamports":2,"bin_array_probe":"probed",
                "resize_tx_count":20,"tx_fee_lamports":3,"total_upfront_lamports":6,
                "refundable_lamports":1,"non_refundable_lamports":5}"#,
        )
        .unwrap();
        assert_eq!(q.clamped, Some(true));
        assert_eq!(q.bin_array_probe.as_deref(), Some("probed"));
        assert_eq!(q.total_bins, Some(1400));
    }

    #[test]
    fn a_claimable_fee_decodes_with_its_decimals() {
        let pos: Position = serde_json::from_str(
            r#"{"id":"p","fees_claimable_x":{"raw":1234567,"decimals":6},"claimable_fees_usd":null}"#,
        )
        .unwrap();
        let x = pos.fees_claimable_x.unwrap();
        assert_eq!(x.raw, Some(1_234_567));
        assert_eq!(x.to_f64(), Some(1.234567));
        assert!(pos.claimable_fees_usd.is_none());
    }

    #[test]
    fn a_position_range_carries_its_bins() {
        let pos: AgentPosition = serde_json::from_str(
            r#"{"position_address":"P","in_range":false,"dex":"meteora_dlmm",
                "bins":[{"bin_id":1,"weight":0.5,"is_active":true,"in_target_range":true}],
                "price_samples":[1.0,1.1]}"#,
        )
        .unwrap();
        assert_eq!(pos.bins.len(), 1);
        assert_eq!(pos.bins[0].is_active, Some(true));
        assert_eq!(pos.price_samples, vec![1.0, 1.1]);
        assert_eq!(pos.in_range, Some(false));
    }
}

// --------------------------------------------------------------------------
// Leaderboard, sharing and follows (0.4.0)
// --------------------------------------------------------------------------

/// What a copy of a shared agent starts from: venue, pool, strategy and the
/// strategy config with anything owner-specific removed.
/// [`AgentCopy::to_new_agent`] turns it into a create body.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentCopy {
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub strategy: Option<String>,
    pub config: serde_json::Value,
}

impl AgentCopy {
    /// A [`NewAgent`] on YOUR wallet with this copy's venue, pool, strategy
    /// and config. `None` when the copy carries no strategy or venue.
    pub fn to_new_agent(
        &self,
        name: impl Into<String>,
        wallet_address: impl Into<String>,
    ) -> Option<NewAgent> {
        let dex = self.dex.clone().filter(|s| !s.is_empty())?;
        let strategy = self.strategy.clone().filter(|s| !s.is_empty())?;
        let config = if self.config.is_object() {
            self.config.clone()
        } else {
            serde_json::json!({ "kind": strategy })
        };
        let mut agent = NewAgent::new(name, wallet_address, dex, strategy, config);
        agent.pool_address = self.pool_address.clone();
        Some(agent)
    }
}

/// One row of the Top Ponkillionaires board.
///
/// `rank` is `None` on an unranked row and `unranked_reason` says why. USD
/// figures are decimal strings, `None` when the link hides USD or the figure
/// cannot be priced. Nested blocks the board may grow are kept as JSON.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LeaderboardRow {
    pub rank: Option<i64>,
    pub slug: Option<String>,
    /// `solana`, or the EVM chain the agent runs on. On an EVM row `dex` is
    /// an EVM venue id and `pool_address`, `token_x_mint` and `token_y_mint`
    /// are CAIP ids ([`crate::evm::parse_evm_id`]).
    pub chain: Option<String>,
    pub dex: Option<String>,
    pub strategy: Option<String>,
    pub pool_address: Option<String>,
    pub token_x_mint: Option<String>,
    pub token_y_mint: Option<String>,
    pub running_since: Option<String>,
    pub vs_hodl_pct: Option<f64>,
    pub score_pct: Option<f64>,
    pub pnl_pct: Option<f64>,
    pub drawdown_pct: Option<f64>,
    pub unranked_reason: Option<String>,
    pub owner_key: Option<String>,
    pub handle: Option<String>,
    pub usd_hidden: Option<bool>,
    pub window: Option<String>,
    pub pnl_usd: Option<String>,
    pub roi_pct: Option<f64>,
    pub basis_usd: Option<String>,
    pub fees_realized_usd: Option<String>,
    pub fees_earned_usd: Option<String>,
    pub fees_unclaimed_usd: Option<String>,
    pub deposited_usd: Option<String>,
    pub spark: Vec<Option<f64>>,
    /// The span `spark` covers: its first and last value reading.
    pub spark_from: Option<String>,
    pub spark_until: Option<String>,
    pub followers: Option<i64>,
    pub crew: Option<String>,
    pub win_rate: Option<serde_json::Value>,
    pub copy: AgentCopy,
}

/// `GET /public/agents-leaderboard`: ranked and unranked shared agents.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Leaderboard {
    pub ranked: Vec<LeaderboardRow>,
    pub unranked: Vec<LeaderboardRow>,
    /// `24h`, `7d`, `30d` or `all`.
    pub window: Option<String>,
    pub min_days: Option<i64>,
    pub min_hodl_usd: Option<f64>,
    pub min_win_samples: Option<i64>,
    /// The chain ids this answer covers: every chain unless the request
    /// named some. Under a filter `rank` is numbered from 1 over the rows
    /// kept and `totals` are their totals.
    pub chains: Vec<String>,
    /// The board header (shared, ranked, LPers, crews, verified, summed
    /// figures), as sent.
    pub totals: Option<serde_json::Value>,
    pub computed_at: Option<String>,
}

/// `GET /public/agents/{slug}`: a shared agent's public profile.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PublicAgent {
    pub slug: Option<String>,
    pub usd_hidden: Option<bool>,
    pub shared_at: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub token_x_mint: Option<String>,
    pub token_y_mint: Option<String>,
    pub bin_step: Option<u16>,
    pub strategy: Option<String>,
    pub status: Option<String>,
    pub running_since: Option<String>,
    /// `None` with `performance_unavailable` naming the reason.
    pub performance: Option<serde_json::Value>,
    pub performance_unavailable: Option<String>,
    pub proof: Option<serde_json::Value>,
    pub counts: Option<serde_json::Value>,
    pub copy: AgentCopy,
    pub owner_key: Option<String>,
    pub handle: Option<String>,
    pub followers: Option<i64>,
    pub win_rate: Option<serde_json::Value>,
    pub crew: Option<String>,
    /// Present only when the owner turned on-chain proof on, and never beside
    /// a percent-only link.
    pub onchain: Option<serde_json::Value>,
    pub computed_at: Option<String>,
}

/// An agent's position value over time against holding its opening tokens.
/// A bucket with no reading is null in `points`, never interpolated.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ValueHistory {
    pub range: Option<String>,
    pub bucket_secs: Option<i64>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub points: Vec<serde_json::Value>,
    pub hodl_since: Option<String>,
    pub positions: Option<u64>,
}

/// An agent's live public link. `path` is site-relative (`/ponkillionaires/<slug>`), and
/// `show_onchain` is always false while `hide_usd` is set.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PublicLink {
    pub slug: Option<String>,
    pub path: Option<String>,
    pub hide_usd: Option<bool>,
    pub show_onchain: Option<bool>,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LinkRevoked {
    pub revoked: Option<bool>,
}

/// The result of a follow or unfollow, with the agent's follower count.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Follow {
    pub slug: Option<String>,
    pub following: Option<bool>,
    pub followers: Option<i64>,
}

/// Slugs this account follows, newest first.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Follows {
    pub slugs: Vec<String>,
}

// --------------------------------------------------------------------------
// Points and referrals (0.4.0)
// --------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PointsSeason {
    pub id: Option<String>,
    pub name: Option<String>,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub multiplier: Option<String>,
}

/// This account's standing in the active season. `season` is `None` between
/// seasons. Points are decimal strings; `rank` is `None` until earned.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MyPoints {
    pub season: Option<PointsSeason>,
    pub total_points: Option<String>,
    pub tvl_time_points: Option<String>,
    pub fee_paid_points: Option<String>,
    pub referral_points: Option<String>,
    pub event_count: Option<i64>,
    pub rank: Option<i64>,
    pub participant_count: Option<i64>,
}

/// One points row. `display_code` is a referral code, never a wallet.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PointsEntry {
    pub rank: Option<i64>,
    pub display_code: Option<String>,
    pub total_points: Option<String>,
    pub tvl_time_points: Option<String>,
    pub fee_paid_points: Option<String>,
    pub referral_points: Option<String>,
    pub is_me: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PointsLeaderboard {
    pub season: Option<PointsSeason>,
    pub participant_count: Option<i64>,
    pub entries: Vec<PointsEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ReferralCode {
    pub code: Option<String>,
    pub label: Option<String>,
    pub created_at: Option<String>,
}

/// Referral codes, handle and money. EARNED (`total_earned_usd`), OWED
/// (`owed_usd`) and UNPROVEN (`unproven_usd`) are three different facts:
/// never add them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Referral {
    pub code: Option<String>,
    pub codes: Vec<ReferralCode>,
    pub referred_by_code: Option<String>,
    pub referred_count: Option<i64>,
    pub total_payouts: Option<i64>,
    pub total_earned_usd: Option<f64>,
    pub back_paid_usd: Option<f64>,
    pub back_paid_events: Option<i64>,
    pub owed_usd: Option<f64>,
    pub owed_events: Option<i64>,
    pub owed_unpriced_events: Option<i64>,
    pub unproven_usd: Option<f64>,
    pub unproven_events: Option<i64>,
    pub unpriced_payouts: Option<i64>,
    pub creator_handle: Option<String>,
    pub referred_active_agents: Option<i64>,
    pub referred_lp_fees_usd: Option<f64>,
    pub handle: Option<String>,
    pub creator_application: Option<serde_json::Value>,
    /// Owed and not yet paid out, USD, and the events behind it.
    pub accrued_unpaid_usd: Option<f64>,
    pub accrued_unpaid_events: Option<i64>,
    pub operator: Option<bool>,
    /// Your share of ponk's platform fee on the agent yield of the people you
    /// referred, in bps, paid inside the fee transaction.
    pub share_bps: Option<u16>,
    /// No longer sent since the flat rate; reads `None`.
    pub tier: Option<ReferralTier>,
    /// No longer sent since the flat rate; reads `None`.
    pub programme: Option<ReferralProgramme>,
}

/// One rung of the referral ladder. `share_bps` is bps of ponk's platform fee.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ReferralTierStep {
    pub tier: Option<u8>,
    pub min_fees_usd: Option<u64>,
    pub share_bps: Option<u16>,
}

/// Your referral tier, from the platform fees your referred users paid over
/// the trailing `window_days`. One level only: nobody above you earns on the
/// people you referred. `referred_fees_usd` is `None` when it could not be
/// read; the share is then the base rate and no progress should be shown.
/// `next` is `None` at the top. Every share comes out of ponk's fee and never
/// changes what a user pays.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ReferralTier {
    pub current: Option<u8>,
    pub share_bps: Option<u16>,
    pub referred_fees_usd: Option<f64>,
    pub window_days: Option<i32>,
    pub next: Option<ReferralTierStep>,
}

/// The programme's constants, lowest rung first.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ReferralProgramme {
    pub ladder: Vec<ReferralTierStep>,
    pub window_days: Option<i32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CreatorTotals {
    pub referred_wallets: Option<i64>,
    pub referred_with_active_agent: Option<i64>,
    pub active_agents: Option<i64>,
    pub lp_fees_usd: Option<f64>,
    pub ponk_fees_usd: Option<f64>,
    pub earned_usd: Option<f64>,
    pub fee_events: Option<i64>,
    pub unpriced_events: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CreatorDay {
    /// UTC calendar day, `YYYY-MM-DD`.
    pub day: Option<String>,
    pub signups: Option<i64>,
    pub lp_fees_usd: Option<f64>,
    pub ponk_fees_usd: Option<f64>,
    pub earned_usd: Option<f64>,
    pub fee_events: Option<i64>,
}

/// The Creator dashboard: totals and one row per UTC day, oldest first.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CreatorDashboard {
    pub handle: Option<String>,
    pub granted_at: Option<String>,
    pub totals: CreatorTotals,
    pub days: Vec<CreatorDay>,
}

/// Whether a `/r/<handle>` can be claimed; `reason` when it cannot.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HandleCheck {
    pub handle: Option<String>,
    pub available: Option<bool>,
    pub reason: Option<String>,
}

/// `GET /public/referral/{code}`: the code exists, and `creator` when it is a
/// Creator's handle. Reveals no wallet and no figure.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PublicReferral {
    pub code: Option<String>,
    pub creator: Option<bool>,
}

// -- live agents activity ----------------------------------------------------

/// One event on the live agents strip. It carries no identity at all.
///
/// `kind` is `open`, `rebalance`, `compound`, `claim`, `exit` or `hold`.
/// `coarse` means `at` was truncated to the start of its hour. `usd` is a
/// decimal string; `usd_kind` is `fees` (realized net fees of a compound or
/// claim) or `margin` (the rebalance gate's benefit minus cost on a hold).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ActivityEvent {
    pub key: Option<String>,
    pub kind: Option<String>,
    pub at: Option<String>,
    pub coarse: Option<bool>,
    pub dex: Option<String>,
    pub token_x_mint: Option<String>,
    pub token_y_mint: Option<String>,
    pub usd: Option<String>,
    pub usd_kind: Option<String>,
    pub reason_key: Option<String>,
    pub evaluations: Option<i64>,
    pub last_seen_at: Option<String>,
    /// The pair named for display.
    pub token_x: Option<TokenLabel>,
    pub token_y: Option<TokenLabel>,
}

/// `GET /public/agents-activity`: the board agents' actions of the last 24
/// hours and every live hold. `holding` counts agents holding right now.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentsActivity {
    pub events: Vec<ActivityEvent>,
    pub holding: Option<i64>,
    /// Every live hold's evaluations summed (the strip's "checked N times").
    pub checks: Option<i64>,
    pub computed_at: Option<String>,
}

// -- weekly Ponkillionaires --------------------------------------------------

/// A weekly prize: the agent fee rate for the following week
/// (`fee_rate_pct`, in percent) plus points.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WeekPrize {
    pub rank: Option<i64>,
    pub fee_rate_pct: Option<f64>,
    pub points: Option<i64>,
}

/// A row of this week's race. `prize` is what the rank would win if the week
/// ended now, `None` for a row in loss. `handle`, `display_name` and `wallet`
/// appear only when the owner chose to show them on the board.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WeekStanding {
    pub rank: Option<i64>,
    pub pnl_usd: Option<f64>,
    pub agents: Option<i64>,
    pub deployed_usd: Option<f64>,
    pub prize: Option<WeekPrize>,
    pub owner_key: Option<String>,
    pub handle: Option<String>,
    pub display_name: Option<String>,
    pub wallet: Option<String>,
}

/// A settled winner; the prize rate runs from `rate_from` to `rate_until`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WeekWinner {
    pub rank: Option<i64>,
    pub pnl_usd: Option<f64>,
    pub agents: Option<i64>,
    pub fee_rate_pct: Option<f64>,
    pub points: Option<f64>,
    pub rate_from: Option<String>,
    pub rate_until: Option<String>,
    pub owner_key: Option<String>,
    pub handle: Option<String>,
    pub display_name: Option<String>,
    pub wallet: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LastWeek {
    pub week_start: Option<String>,
    pub settled: Option<bool>,
    pub winners: Vec<WeekWinner>,
}

/// `GET /public/ponkillionaires/week`: this week's race for the top three and
/// last week's winners. Resets Monday 00:00 UTC (`resets_at`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PonkillionairesWeek {
    pub week_start: Option<String>,
    pub resets_at: Option<String>,
    pub prizes: Vec<WeekPrize>,
    pub min_peak_usd: Option<i64>,
    pub min_running_days: Option<i64>,
    pub standings: Vec<WeekStanding>,
    pub last_week: Option<LastWeek>,
    pub computed_at: Option<String>,
}

// -- X Tracker ---------------------------------------------------------------

/// A tracked X account. `handle` is lowercase; `screen_name` keeps its case.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XAccount {
    pub handle: Option<String>,
    pub screen_name: Option<String>,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    pub followers: Option<i64>,
    pub category: Option<String>,
}

/// A token an event's post named.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XTokenRef {
    pub mint: Option<String>,
    pub symbol: Option<String>,
    /// `solana`, the EVM chain the token is on (then `mint` is its CAIP id),
    /// or `evm` for a bare address the post did not place on one chain.
    pub chain: Option<String>,
}

/// A token a post names, with how it has done since that post.
///
/// `chain` is `solana`, the EVM chain the token is on (then `mint` is its
/// CAIP id), or `evm` for a bare `0x` address that is a token on several
/// chains in a post that does not say which: then `mint` is the bare
/// address, `chains` lists the candidates, and the price, first call and
/// multiple are `None`. The call figures are the reads taken when the post
/// was seen; `multiple` is price now over the call price.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XPostToken {
    pub mint: Option<String>,
    pub symbol: Option<String>,
    pub chain: Option<String>,
    /// The candidate chains of an ambiguous address. Empty otherwise.
    pub chains: Vec<String>,
    pub call_price_usd: Option<f64>,
    pub call_mcap_usd: Option<f64>,
    pub price_usd: Option<f64>,
    pub mcap_usd: Option<f64>,
    pub liquidity_usd: Option<f64>,
    pub multiple: Option<f64>,
    /// This post is the earliest mention of the token by any tracked account.
    pub first_call: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XAuthor {
    pub screen_name: Option<String>,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XMetrics {
    pub views: Option<i64>,
    pub likes: Option<i64>,
    pub replies: Option<i64>,
    pub reposts: Option<i64>,
}

/// A post on the feed. `tokens` are the tokens it names, each with its
/// chain ([`XPostToken`]; 0.15.0 typed them as [`XTokenRef`]).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XPost {
    pub id: Option<String>,
    pub kind: Option<String>,
    pub url: Option<String>,
    pub text: Option<String>,
    pub created_at: Option<String>,
    pub seen_at: Option<String>,
    pub latency_secs: Option<i64>,
    pub is_backfill: Option<bool>,
    pub reply_to: Option<String>,
    pub author: Option<XAuthor>,
    pub media: Vec<serde_json::Value>,
    pub quote: Option<serde_json::Value>,
    pub card: Option<serde_json::Value>,
    pub metrics: Option<XMetrics>,
    pub tokens: Vec<XPostToken>,
    pub cashtags: Vec<String>,
    pub deleted_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XEventPost {
    pub id: Option<String>,
    pub url: Option<String>,
    pub text: Option<String>,
    pub created_at: Option<String>,
    pub tokens: Vec<XTokenRef>,
}

/// A change on a tracked account, with `before` and `after` where they apply.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XEvent {
    pub id: Option<i64>,
    pub kind: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub detail: Option<serde_json::Value>,
    pub at: Option<String>,
    pub post: Option<XEventPost>,
}

/// One feed row. `item_type` (the JSON `type`) is `post` or `event`, and the
/// matching field is set.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XFeedItem {
    #[serde(rename = "type")]
    pub item_type: Option<String>,
    pub key: Option<String>,
    pub account: Option<XAccount>,
    pub post: Option<XPost>,
    pub event: Option<XEvent>,
}

/// The feed's data source. `state` is `live`, `degraded`, `down` or `starting`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XSource {
    pub name: Option<String>,
    pub url: Option<String>,
    pub state: Option<String>,
    pub last_ok_at: Option<String>,
    pub last_error_at: Option<String>,
    pub last_error: Option<String>,
    pub requests_1h: Option<i64>,
    pub rate_limited_1h: Option<i64>,
    pub median_latency_secs: Option<i64>,
    pub accounts_fresh: Option<i64>,
    pub accounts_active: Option<i64>,
    pub hot_secs: Option<u64>,
    pub normal_secs: Option<u64>,
    pub cold_secs: Option<u64>,
}

/// A page of the X feed, newest first. Pass `next_before` back as `before`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XFeed {
    pub items: Vec<XFeedItem>,
    pub next_before: Option<String>,
    pub source: Option<XSource>,
    /// The chain ids this page covers.
    pub chains: Vec<String>,
}

/// The first tracked account to post a token, with the price when seen.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XFirstCall {
    pub handle: Option<String>,
    pub screen_name: Option<String>,
    pub avatar_url: Option<String>,
    pub post_id: Option<String>,
    pub url: Option<String>,
    pub at: Option<String>,
    pub price_usd: Option<f64>,
    pub mcap_usd: Option<f64>,
}

/// A token trending on X. `multiple` is price now over the first call's price.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XTrendingToken {
    pub mint: Option<String>,
    /// `solana`, the EVM chain the token is on, or `evm` with `chains` (the
    /// candidates) for an address the posts did not place on one chain.
    pub chain: Option<String>,
    pub chains: Vec<String>,
    pub symbol: Option<String>,
    pub name: Option<String>,
    pub accounts_1h: Option<i64>,
    pub accounts_24h: Option<i64>,
    pub mentions_24h: Option<i64>,
    pub last_at: Option<String>,
    pub first_call: Option<XFirstCall>,
    pub price_usd: Option<f64>,
    pub mcap_usd: Option<f64>,
    pub multiple: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XTrending {
    pub window: Option<String>,
    pub tokens: Vec<XTrendingToken>,
    /// The chain ids the ranking is computed over.
    pub chains: Vec<String>,
    pub computed_at: Option<String>,
}

/// A caller's record. Medians and `best` are price multiples after the call;
/// `hit_rate` is the share of 24h-marked calls that were up, as a fraction.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XCaller {
    pub account: Option<XAccount>,
    pub calls: Option<i64>,
    pub priced_calls: Option<i64>,
    pub median_1h: Option<f64>,
    pub median_24h: Option<f64>,
    pub best: Option<f64>,
    pub hit_rate: Option<f64>,
    pub scored_24h: Option<i64>,
    pub last_call_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XCallers {
    pub days: Option<i64>,
    pub callers: Vec<XCaller>,
    /// The chain ids the board is computed over: a caller's record under one
    /// chain is their calls on it.
    pub chains: Vec<String>,
    pub computed_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XTokenMention {
    pub account: Option<XAccount>,
    pub post_id: Option<String>,
    pub url: Option<String>,
    pub text: Option<String>,
    pub kind: Option<String>,
    pub at: Option<String>,
    pub price_usd: Option<f64>,
    pub mcap_usd: Option<f64>,
    pub deleted: Option<bool>,
}

/// Every tracked mention of one token, its first call and its multiple since.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XToken {
    pub mint: Option<String>,
    /// `solana`, or the EVM chain the token is on.
    pub chain: Option<String>,
    /// Where an EVM token's price came from: `chainlink`, `onchain_pool`,
    /// `coingecko`, `defillama` or `dexscreener`. `None` on Solana.
    pub price_source: Option<String>,
    pub symbol: Option<String>,
    pub accounts_1h: Option<i64>,
    pub accounts_24h: Option<i64>,
    pub first_call: Option<XFirstCall>,
    pub price_usd: Option<f64>,
    pub multiple: Option<f64>,
    pub mentions: Vec<XTokenMention>,
}

/// A directory account. `status` is `active` or `not_found`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XDirectoryEntry {
    pub handle: Option<String>,
    pub screen_name: Option<String>,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    pub followers: Option<i64>,
    pub category: Option<String>,
    pub is_default: Option<bool>,
    pub status: Option<String>,
    /// `ok`, `unreadable` (the source has not answered for it lately) or
    /// `not_found`.
    pub read_state: Option<String>,
    pub last_ok_at: Option<String>,
    pub followed: Option<bool>,
    pub muted: Option<bool>,
    pub alerting: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XDirectory {
    pub accounts: Vec<XDirectoryEntry>,
    pub hidden_categories: Vec<String>,
    pub categories: Vec<String>,
}

// -- Wallet Tracker ----------------------------------------------------------

/// Who a feed row belongs to. `source` is `ponkillionaire`, `agent`,
/// `notable`, `mine`, or `None` for a wallet read on demand.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TrackedWalletRef {
    pub address: Option<String>,
    pub label: Option<String>,
    pub emoji: Option<String>,
    pub color: Option<String>,
    pub source: Option<String>,
    pub agent_slug: Option<String>,
}

/// One token movement. `amount` is a base-unit string, `dir` is `in` or `out`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletLeg {
    pub mint: Option<String>,
    pub symbol: Option<String>,
    pub amount: Option<String>,
    pub decimals: Option<u8>,
    pub dir: Option<String>,
    pub usd: Option<f64>,
}

/// A swap or liquidity action by a tracked wallet, with its signature.
///
/// On an EVM event `signature` is the transaction hash, `pool`, `position`,
/// `token_mint` and each leg's `mint` are CAIP ids, and `venue` is an EVM dex
/// id or `other`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletEvent {
    pub key: Option<String>,
    /// `solana`, or the EVM chain the transaction is on.
    pub chain: Option<String>,
    /// The transaction on Solscan or the chain's explorer.
    pub explorer_url: Option<String>,
    pub signature: Option<String>,
    pub kind: Option<String>,
    pub venue: Option<String>,
    pub pool: Option<String>,
    pub position: Option<String>,
    pub token_mint: Option<String>,
    pub legs: Vec<WalletLeg>,
    pub usd: Option<f64>,
    pub block_time: Option<String>,
    pub seen_at: Option<String>,
    pub is_backfill: Option<bool>,
    pub wallet: Option<TrackedWalletRef>,
}

/// The wallet reader's state on one EVM chain.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletEvmSource {
    pub chain: Option<String>,
    /// `live`, `slowed` or `starting`.
    pub state: Option<String>,
    /// Wallets carried on this chain, and those read at least once.
    pub wallets_tracked: Option<i64>,
    pub wallets_read: Option<i64>,
    pub last_ok_at: Option<String>,
    /// `webhook` when the provider pushes this chain's activity (events in
    /// seconds), `poll` when the tracker reads on a timer.
    pub cadence: Option<String>,
    /// Minutes between timed reads of a wallet with alerts on.
    pub poll_minutes: Option<i64>,
}

/// The chain reader's state: `live`, `slowed` or `starting`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletSource {
    pub state: Option<String>,
    pub wallets_fresh: Option<i64>,
    pub wallets_tracked: Option<i64>,
    pub last_ok_at: Option<String>,
    /// One entry per EVM chain the tracker reads, BNB Chain first. Empty
    /// while EVM wallets are switched off: offer a chain only when listed.
    pub evm: Vec<WalletEvmSource>,
}

/// A page of wallet activity, newest first. `next_before` is the cursor.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletFeed {
    pub items: Vec<WalletEvent>,
    pub next_before: Option<String>,
    pub source: Option<WalletSource>,
    /// The chain ids this page covers.
    pub chains: Vec<String>,
}

/// A wallet on the curated list and where it comes from (`kind`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CuratedWallet {
    pub address: Option<String>,
    pub label: Option<String>,
    pub kind: Option<String>,
    pub agent_slug: Option<String>,
    pub source: Option<String>,
    pub muted: Option<bool>,
    pub last_activity_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CuratedWallets {
    pub defaults: Vec<CuratedWallet>,
}

/// Any wallet's recent swaps and LP actions. `mode` is `tracked` (from what
/// the tracker stored), `live` (a Solana wallet read from chain for this
/// request) or `untracked` (an EVM wallet nobody tracks yet: no items).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletActivity {
    pub address: Option<String>,
    pub mode: Option<String>,
    pub items: Vec<WalletEvent>,
    pub next_before: Option<String>,
    pub last_ok_at: Option<String>,
}

// ---------------------------------------------------------------------------
// The agent fleet: batches, funding and the fleet read (0.6.0)
// ---------------------------------------------------------------------------

/// The answer to [`crate::Client::create_agent_wallet`]: the agent's own
/// managed wallet.
///
/// `created` is true when this call made it and false when an existing active
/// one came back, so calling twice is safe. An empty wallet grants no
/// authority: nothing signs from it until the owner signs a custody mandate
/// in the app.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentWalletCreated {
    pub pubkey: Option<String>,
    pub status: Option<String>,
    /// RFC 3339.
    pub created_at: Option<String>,
    pub created: Option<bool>,
    /// For an agent on an EVM chain the answer is the wallet view instead:
    /// the deposit address on `chain` (EIP-55), the gas coin, what the first
    /// open needs in wei, and the mandate status (`None` until one is
    /// signed). Read it in full with [`crate::Client::agent_wallet`].
    pub address: Option<String>,
    pub chain: Option<String>,
    pub native_symbol: Option<String>,
    pub min_open_wei: Option<String>,
    pub mandate_status: Option<String>,
}

/// One agent's outcome inside a batch.
///
/// `outcome` is `done`, `failed` or `running`. `running` is not a failure:
/// the work is still going on the server, detached from the request, and
/// [`crate::Client::get_batch`] collects it. A `failed` item always carries
/// `error` (a plain sentence) plus `status` and `code` to branch on.
/// `result` is the single-agent call's own answer, verbatim: `{"agent",
/// "wallet"}` (plus `wallet_error`) for a create, the [`Withdrawal`] shape
/// for an exit or a withdraw.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FleetBatchItem {
    pub index: Option<usize>,
    /// `None` on a create that failed.
    pub agent_id: Option<String>,
    pub outcome: Option<String>,
    pub ok: Option<bool>,
    pub status: Option<u16>,
    pub code: Option<String>,
    pub error: Option<String>,
    pub result: Option<serde_json::Value>,
}

impl FleetBatchItem {
    /// The created agent on a create item.
    pub fn agent(&self) -> Option<Agent> {
        let a = self.result.as_ref()?.get("agent")?;
        serde_json::from_value(a.clone()).ok()
    }

    /// The receipt on a done exit or withdraw item.
    pub fn withdrawal(&self) -> Option<Withdrawal> {
        let r = self.result.as_ref()?;
        r.get("signature")?;
        serde_json::from_value(r.clone()).ok()
    }
}

/// A create, exit, withdraw or claim over many agents.
///
/// `kind` is `create`, `exit`, `withdraw` or `claim`, and `done + failed +
/// running + unknown + skipped == total`. The server answers once its fund deadline passes; whatever is
/// still in flight then is `running`, and the batch keeps going after the
/// response. Poll [`crate::Client::get_batch`] until `running == 0`. A
/// finished batch is kept for 30 minutes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FleetBatch {
    pub batch_id: Option<String>,
    pub kind: Option<String>,
    pub total: usize,
    pub done: usize,
    pub failed: usize,
    pub running: usize,
    /// Sent and not confirmed (`outcome_unknown`): read the state before
    /// doing anything again. Never retried by the batch.
    pub unknown: usize,
    /// Nothing to do and nothing sent (`nothing_to_collect` on a claim).
    pub skipped: usize,
    pub items: Vec<FleetBatchItem>,
}

/// One agent to fund in [`crate::Client::fund_prepare`]. The destination is
/// never part of the request: the server resolves the agent's own wallet.
#[derive(Debug, Clone, Default, Serialize)]
pub struct FundRequest {
    pub agent_id: String,
    /// Exact lamports to send. `None` tops the wallet up to the venue's
    /// recommended opening balance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lamports: Option<u64>,
}

impl FundRequest {
    /// Top this agent's wallet up to its recommended opening balance.
    pub fn top_up(agent_id: impl Into<String>) -> Self {
        Self {
            agent_id: agent_id.into(),
            lamports: None,
        }
    }

    /// Send exactly `lamports`.
    pub fn exact(agent_id: impl Into<String>, lamports: u64) -> Self {
        Self {
            agent_id: agent_id.into(),
            lamports: Some(lamports),
        }
    }
}

/// One agent in a funding plan.
///
/// `ok` false carries `refusal`, a sentence saying why the agent was left
/// out. `needs_mandate` is true when the agent cannot act on these funds
/// until its owner signs a custody mandate in the app.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FundItem {
    pub agent_id: Option<String>,
    pub ok: Option<bool>,
    /// The agent's own managed wallet, resolved by the server.
    pub wallet: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub lamports: Option<u64>,
    pub current_lamports: Option<u64>,
    pub recommended_open_lamports: Option<u64>,
    pub needs_mandate: Option<bool>,
    pub refusal: Option<String>,
}

/// One SystemProgram transfer inside a funding transaction.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FundTransfer {
    pub agent_id: Option<String>,
    pub to: Option<String>,
    pub lamports: Option<u64>,
}

/// One UNSIGNED funding transaction: a legacy Solana transaction, base64 of
/// the bincode wire format, with the owner's wallet as fee payer and only
/// signer. Simulated against mainnet before it was returned. This crate
/// never signs it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FundTransaction {
    pub index: Option<usize>,
    pub unsigned_tx_b64: Option<String>,
    pub transfers: Vec<FundTransfer>,
    pub total_lamports: Option<u64>,
    pub simulated: Option<bool>,
    pub units_consumed: Option<u64>,
}

/// Unsigned transfers from your wallet to your agents' own wallets, packed
/// into as few transactions as fit (ten agents fit in one).
///
/// `ok` false carries `refusal` and no transaction. To sign, open each of
/// `sign_urls` on ponk.exchange with the wallet connected (the page also
/// queues each mandate in `needs_mandate`), or sign `unsigned_tx_b64` in
/// wallet software you control before `last_valid_block_height`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FundPlan {
    /// The fee payer and the only signer.
    pub owner: Option<String>,
    pub ok: Option<bool>,
    pub refusal: Option<String>,
    pub balance_lamports: Option<u64>,
    pub total_lamports: Option<u64>,
    pub network_fee_lamports: Option<u64>,
    pub recent_blockhash: Option<String>,
    pub last_valid_block_height: Option<u64>,
    pub transactions: Vec<FundTransaction>,
    pub items: Vec<FundItem>,
    pub needs_mandate: Vec<String>,
    pub sign_urls: Vec<String>,
}

/// One agent with its wallet, mandate and performance.
///
/// A part that is `None` because its read FAILED, rather than because there
/// is nothing, is named in `read_errors`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FleetRow {
    pub agent: Agent,
    /// `None` before the agent has its own wallet.
    pub wallet: Option<AgentWallet>,
    /// `None` when no mandate was ever signed.
    pub mandate: Option<Mandate>,
    pub performance: Option<AgentPerformance>,
    pub read_errors: Vec<String>,
}

/// One page of the fleet. `next_offset` is `None` on the last page.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Fleet {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub next_offset: Option<usize>,
    pub rows: Vec<FleetRow>,
}

// ---------------------------------------------------------------------------
// /v1 account parity (0.6.0)
// ---------------------------------------------------------------------------

/// The body of [`crate::Client::rebalance`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct RebalanceRequest {
    pub new_lower_bin_id: i32,
    pub new_upper_bin_id: i32,
    /// The liquidity shape, for example `spot`.
    pub strategy: String,
    /// Basis points; the server default is 50.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_slippage_bps: Option<u16>,
}

/// The receipt for a managed manual rebalance. Read it like
/// [`ActionReceipt`]: a refusal at signing time answers 200 with a failed
/// `status` and `signature == None`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RebalanceReceipt {
    pub action_id: Option<String>,
    pub signature: Option<String>,
    pub status: Option<String>,
    pub action_status: Option<String>,
    /// The new position once one opened.
    pub position_address: Option<String>,
    pub compute_units_consumed: Option<u64>,
    pub error_message: Option<String>,
    pub risk_approved: Option<bool>,
    pub risk_failed_checks: Vec<String>,
}

/// How long the position was in range. `pct` is `None` when nothing was
/// observed, never zero.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TimeInRange {
    pub in_range_secs: Option<i64>,
    pub observed_secs: Option<i64>,
    pub pct: Option<f64>,
    pub readings: Option<i64>,
}

/// One cost of an action. `usd` is `None`, with `reason`, when not measured.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CostLeg {
    pub usd: Option<String>,
    pub reason: Option<String>,
}

/// What one action cost. `total_usd` is `None` unless every leg is known.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ActionCosts {
    pub network: Option<CostLeg>,
    pub swap: Option<CostLeg>,
    pub rent: Option<CostLeg>,
    pub ponk_fee: Option<CostLeg>,
    pub total_usd: Option<String>,
    pub modelled_usd: Option<String>,
}

/// One action the agent took, what it cost, and what it earned while held.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProofAction {
    pub kind: Option<String>,
    pub at: Option<String>,
    pub tx_signature: Option<String>,
    pub trigger_key: Option<String>,
    pub costs: Option<ActionCosts>,
    pub earned_usd: Option<String>,
    pub earned_reason: Option<String>,
    pub held_secs: Option<i64>,
    pub open: Option<bool>,
    pub within_measured_range: Option<bool>,
}

/// Whether the agent's actions paid for themselves, from the ledger.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentProof {
    pub window_hours: Option<i64>,
    pub since: Option<String>,
    pub time_in_range: Option<TimeInRange>,
    pub gap_cap_secs: Option<i64>,
    pub actions: Vec<ProofAction>,
    pub earned_usd: Option<String>,
    pub earned_known: Option<i64>,
    pub earned_countable: Option<i64>,
    pub measured_cost_usd: Option<String>,
    pub cost_legs_known: Option<i64>,
    pub cost_legs_total: Option<i64>,
}

/// One bucket of the range history.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RangePoint {
    pub t: Option<String>,
    pub active: Option<i32>,
    pub lower: Option<i32>,
    pub upper: Option<i32>,
    pub in_range: Option<bool>,
    pub price: Option<f64>,
    pub lower_price: Option<f64>,
    pub upper_price: Option<f64>,
}

/// Where the price sat against the agent's range over time.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RangeHistory {
    pub range: Option<String>,
    pub bucket_secs: Option<i64>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub price_now: Option<f64>,
    pub active_now: Option<i32>,
    pub in_range_share: Option<f64>,
    pub points: Vec<RangePoint>,
}

/// One position in the portfolio summary. `None` is unpriced, not zero.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PortfolioPosition {
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub value_usd: Option<f64>,
    pub cost_basis_usd: Option<f64>,
    pub pnl_usd: Option<f64>,
    pub pnl_pct: Option<f64>,
    pub claimable_fees_usd: Option<f64>,
    pub price_pnl_usd: Option<f64>,
    pub fee_pnl_usd: Option<f64>,
    pub il_usd: Option<f64>,
    pub vs_hodl_usd: Option<f64>,
    pub fee_apr_pct: Option<f64>,
    pub fees_per_day_usd: Option<f64>,
    pub fees_earned_usd: Option<f64>,
}

/// `t` is unix seconds.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PortfolioSeriesPoint {
    pub t: Option<i64>,
    pub value_usd: Option<f64>,
}

/// The account's LP portfolio summary.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Portfolio {
    pub total_position_value_usd: Option<f64>,
    pub all_time_deposit_usd: Option<f64>,
    pub fees_claimed_usd: Option<f64>,
    pub claimable_fees_usd: Option<f64>,
    pub total_pnl_usd: Option<f64>,
    pub total_pnl_pct: Option<f64>,
    pub avg_invested_usd: Option<f64>,
    pub win_rate_pct: Option<f64>,
    pub biggest_win_usd: Option<f64>,
    pub position_count: Option<i64>,
    pub price_pnl_usd: Option<f64>,
    pub fee_pnl_usd: Option<f64>,
    pub il_usd: Option<f64>,
    pub vs_hodl_usd: Option<f64>,
    pub vs_hodl_measured: Option<i64>,
    pub vs_hodl_positions: Option<i64>,
    pub fee_apr_pct: Option<f64>,
    pub positions: Vec<PortfolioPosition>,
    pub series: Vec<PortfolioSeriesPoint>,
}

/// `value_usd` is `None` for a bucket holding an unpriced position.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PortfolioHistoryPoint {
    pub t: Option<String>,
    pub value_usd: Option<f64>,
    pub fees_usd: Option<f64>,
    pub realized_usd: Option<f64>,
    pub unpriced: Option<u32>,
}

/// One UTC day of fees and realized PnL.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CalendarDay {
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    pub fees_usd: Option<f64>,
    pub realized_usd: Option<f64>,
    pub pnl_usd: Option<f64>,
    pub events: Option<u32>,
    pub unpriced: Option<u32>,
}

/// The account's value over time, plus a daily calendar.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PortfolioHistory {
    pub range: Option<String>,
    pub bucket_secs: Option<i64>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub points: Vec<PortfolioHistoryPoint>,
    pub incomplete_buckets: Option<usize>,
    pub positions: Option<usize>,
    pub days: Vec<CalendarDay>,
    pub first_record_at: Option<String>,
}

/// One transaction an agent sent, with its on-chain outcome.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Transaction {
    pub id: Option<String>,
    pub agent_id: Option<String>,
    pub agent_name: Option<String>,
    pub signature: Option<String>,
    pub status: Option<String>,
    pub dex: Option<String>,
    pub action_type: Option<String>,
    pub priority_fee_lamports: Option<i64>,
    pub compute_units: Option<i32>,
    pub error_message: Option<String>,
    pub created_at: Option<String>,
    pub confirmed_at: Option<String>,
    pub pnl_delta_usd: Option<String>,
}

/// Something the risk engine flagged or refused.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RiskEvent {
    pub id: Option<String>,
    pub agent_id: Option<String>,
    pub agent_name: Option<String>,
    pub severity: Option<String>,
    pub code: Option<String>,
    pub message: Option<String>,
    pub created_at: Option<String>,
}

/// One platform fee taken on claimed LP fees. Amounts are base-unit strings
/// of `fee_token_mint`; USD is `None` when the token could not be priced.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FeeEvent {
    pub id: Option<String>,
    pub agent_id: Option<String>,
    pub wallet_address: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub position_address: Option<String>,
    pub fee_bps: Option<i32>,
    pub fee_token_mint: Option<String>,
    pub gross_fee_amount: Option<String>,
    pub platform_fee_amount: Option<String>,
    pub user_net_amount: Option<String>,
    pub gross_fee_usd: Option<String>,
    pub platform_fee_usd: Option<String>,
    pub user_net_usd: Option<String>,
    pub platform_fee_wallet: Option<String>,
    pub platform_fee_signature: Option<String>,
    pub status: Option<String>,
    pub error_message: Option<String>,
    pub created_at: Option<String>,
    pub confirmed_at: Option<String>,
}

/// Totals over every fee event of the account, as decimal strings.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FeeSummary {
    pub total_platform_fees_usd: Option<String>,
    pub total_claimed_fees_usd: Option<String>,
    pub total_net_fees_usd: Option<String>,
    pub event_count: Option<i32>,
}

/// One notification from the app's bell.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Notification {
    pub id: Option<String>,
    pub agent_id: Option<String>,
    pub kind: Option<String>,
    pub severity: Option<String>,
    pub title: Option<String>,
    pub message: Option<String>,
    pub status: Option<String>,
    pub metadata: Option<serde_json::Value>,
    pub created_at: Option<String>,
    pub read_at: Option<String>,
    pub dismissed_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UnreadCount {
    pub unread: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ReadAll {
    pub marked: Option<u64>,
}

/// A recommendation an agent raised for its owner. Approving one flips its
/// status only; no transaction is built or signed by the approval.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Recommendation {
    pub id: Option<String>,
    pub agent_id: Option<String>,
    pub recommendation_type: Option<String>,
    pub status: Option<String>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub position_address: Option<String>,
    pub reason: Option<String>,
    pub strategy_snapshot: Option<serde_json::Value>,
    pub risk_result: Option<serde_json::Value>,
    pub transaction_preview: Option<serde_json::Value>,
    pub created_at: Option<String>,
    pub expires_at: Option<String>,
    pub reviewed_at: Option<String>,
    pub acted_at: Option<String>,
    pub dismissed_at: Option<String>,
}

/// Which Telegram messages the account receives. On a PUT, a `None` switch
/// is left out and so left unchanged.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifySettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rebalance_telegram: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mandate_telegram: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weekly_recap_telegram: Option<bool>,
    /// A reply to your comment, or a comment on your call, is DMed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments_telegram: Option<bool>,
    /// Every action a Copy LP follow completed is pushed and DMed. The
    /// notification bell row is written either way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_alerts: Option<bool>,
}

/// A saved agent preset. `overrides` is the normalized document the server
/// stored; `dex` is `None` for any venue except Ponk Clouds.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub id: Option<String>,
    pub name: Option<String>,
    pub overrides: Option<serde_json::Value>,
    pub dex: Option<String>,
    pub created_at: Option<String>,
}

/// The body of [`crate::Client::create_preset`] and
/// [`crate::Client::update_preset`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct NewPreset {
    /// 1 to 60 characters.
    pub name: String,
    /// Validated and clamped by the server.
    pub overrides: serde_json::Value,
    pub dex: Option<String>,
}

// ---------------------------------------------------------------------------
// Swap orders: Jupiter Trigger V2 and Recurring (0.7.0)
// ---------------------------------------------------------------------------

/// A DCA price or market cap band. Give price bounds or market cap bounds,
/// one kind, at least one bound. `trigger_mint` is the volatile leg.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DcaBand {
    pub trigger_mint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_price_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_price_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_mc_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_mc_usd: Option<f64>,
}

/// One order for [`crate::Client::plan_orders`], exactly the wire shape the
/// server validates (`kind` tagged, snake_case). Amounts are base units of
/// the input mint, as strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OrderIntent {
    /// A limit (`target_usd` or `target_mc_usd`) or a trailing order
    /// (`trailing_bps`, 50 to 9000), exactly one. `tp_usd` with `sl_usd`
    /// arms a take-profit and stop-loss on what it buys.
    Limit {
        input_mint: String,
        output_mint: String,
        amount: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_usd: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_mc_usd: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trailing_bps: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tp_usd: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sl_usd: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slippage_bps: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires_in_secs: Option<u64>,
    },
    /// Sell `amount` of a held `input_mint` at a take-profit, a stop-loss or both.
    TpSl {
        input_mint: String,
        output_mint: String,
        amount: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tp_usd: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sl_usd: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires_in_secs: Option<u64>,
    },
    /// `count` rounds (2 to 1000) of `per_order_amount` every
    /// `interval_seconds`, optionally only inside a band.
    Dca {
        input_mint: String,
        output_mint: String,
        per_order_amount: String,
        count: u32,
        interval_seconds: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        band: Option<DcaBand>,
    },
}

impl OrderIntent {
    /// A plain limit order at a USD trigger price.
    pub fn limit(input_mint: &str, output_mint: &str, amount: u64, target_usd: f64) -> Self {
        OrderIntent::Limit {
            input_mint: input_mint.to_string(),
            output_mint: output_mint.to_string(),
            amount: amount.to_string(),
            target_usd: Some(target_usd),
            target_mc_usd: None,
            trailing_bps: None,
            tp_usd: None,
            sl_usd: None,
            slippage_bps: None,
            expires_in_secs: None,
        }
    }

    /// A trailing order.
    pub fn trailing(input_mint: &str, output_mint: &str, amount: u64, trailing_bps: u32) -> Self {
        OrderIntent::Limit {
            input_mint: input_mint.to_string(),
            output_mint: output_mint.to_string(),
            amount: amount.to_string(),
            target_usd: None,
            target_mc_usd: None,
            trailing_bps: Some(trailing_bps),
            tp_usd: None,
            sl_usd: None,
            slippage_bps: None,
            expires_in_secs: None,
        }
    }

    /// A DCA plan without a band.
    pub fn dca(input_mint: &str, output_mint: &str, per_order_amount: u64, count: u32, interval_seconds: u64) -> Self {
        OrderIntent::Dca {
            input_mint: input_mint.to_string(),
            output_mint: output_mint.to_string(),
            per_order_amount: per_order_amount.to_string(),
            count,
            interval_seconds,
            band: None,
        }
    }
}

/// An order to cancel: `family` is `price` or `dca`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrderRef {
    pub family: String,
    pub id: String,
}

/// `POST /v1/orders/plan`: the validated orders and the one link where the
/// owner's wallet signs them all. Nothing was created or signed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OrderPlan {
    pub sign_url: Option<String>,
    pub wallet: Option<String>,
    pub orders: Vec<serde_json::Value>,
    pub cancel: Vec<OrderRef>,
    pub cancel_all: Option<bool>,
    pub signatures: Option<String>,
    pub notes: Vec<String>,
}

/// Jupiter's sign-in challenge. Signing it moves nothing.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct JupiterChallenge {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub challenge: Option<String>,
    pub transaction: Option<String>,
}

/// The wallet's Jupiter session. Pass `access_token` to each order call; it
/// lapses after about 15 minutes. This client never stores it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct JupiterSession {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_at: Option<String>,
}

/// An UNSIGNED deposit (base64) and the `request_id` to create the order with.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DepositCraft {
    pub transaction: Option<String>,
    pub request_id: Option<String>,
    pub receiver_address: Option<String>,
    pub mint: Option<String>,
    pub amount: Option<String>,
    pub token_decimals: Option<u8>,
}

/// A created order; `tx_signature` is the deposit Jupiter landed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OrderCreated {
    pub id: Option<String>,
    pub tx_signature: Option<String>,
    pub deposit_confirmed: Option<bool>,
}

/// Cancel step one (an UNSIGNED withdrawal and `request_id`), or step two
/// (`tx_signature` set once it landed).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OrderCancel {
    pub id: Option<String>,
    pub transaction: Option<String>,
    pub request_id: Option<String>,
    pub refund_amount: Option<String>,
    pub tx_signature: Option<String>,
}

/// One order in a batch cancel or confirm. A `code` of `outcome_unknown` in
/// `error` means the withdrawal may have landed: read the orders first.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OrderBatchItem {
    pub family: Option<String>,
    pub id: Option<String>,
    pub ok: Option<bool>,
    pub result: Option<serde_json::Value>,
    pub error: Option<serde_json::Value>,
}

impl OrderBatchItem {
    /// Jupiter's answer on a prepared or confirmed item.
    pub fn cancel(&self) -> Option<OrderCancel> {
        serde_json::from_value(self.result.clone()?).ok()
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OrderBatch {
    pub total: Option<u32>,
    pub prepared: Option<u32>,
    pub confirmed: Option<u32>,
    pub failed: Option<u32>,
    pub items: Vec<OrderBatchItem>,
}

// ---------------------------------------------------------------------------
// Copy, live follow and Copy LP (0.7.0)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FollowLeader {
    pub name: Option<String>,
    pub slug: Option<String>,
    pub key: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FollowOffer {
    pub kind: Option<String>,
    pub pool_address: Option<String>,
    pub at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct NotCopied {
    pub keys: Vec<String>,
    pub reason: Option<String>,
}

/// A copy's link to the agent it copied. It mirrors CONFIG, never funds.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FollowStatus {
    pub copied: Option<bool>,
    pub following: Option<bool>,
    pub leader: Option<FollowLeader>,
    pub auto_follow_pool_moves: Option<bool>,
    pub pool_moves_enabled: Option<bool>,
    pub mirrored_keys: Vec<String>,
    pub paused_keys: Vec<String>,
    pub offer: Option<FollowOffer>,
    pub last_mirrored_at: Option<String>,
    pub last_error: Option<String>,
    pub not_copied: Vec<NotCopied>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopyFollow {
    pub agent_id: Option<String>,
    pub agent_name: Option<String>,
    pub status: Option<FollowStatus>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopyFollows {
    pub follows: Vec<CopyFollow>,
}

/// A Copy LP mirror's settings.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WalletFollow {
    pub leader_address: Option<String>,
    pub leader_position: Option<String>,
    pub size_pct: Option<f64>,
    pub max_usd_per_action: Option<f64>,
    pub pools: Vec<String>,
    pub min_tvl_usd: Option<f64>,
    pub auto_mirror: Option<bool>,
    pub pool_moves_enabled: Option<bool>,
    pub managed: Option<bool>,
    pub offer_log_id: Option<i64>,
    pub last_mirrored_at: Option<String>,
}

/// The body of [`crate::Client::wallet_follow`]. Unset fields are left out.
#[derive(Debug, Clone, Default, Serialize)]
pub struct WalletFollowRequest {
    /// Required on the first call.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leader: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_usd_per_action: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pools: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_tvl_usd: Option<f64>,
    /// `false` asks before each mirrored move; `true` acts under the mandate.
    pub auto_mirror: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopyLogEntry {
    pub id: Option<i64>,
    pub source: Option<String>,
    pub signature: Option<String>,
    pub leader_kind: Option<String>,
    pub pool: Option<String>,
    pub leader_position: Option<String>,
    pub leader_usd: Option<f64>,
    pub target_usd: Option<f64>,
    pub outcome: Option<String>,
    pub reason_code: Option<String>,
    pub reason: Option<String>,
    pub leader_at: Option<String>,
    pub at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopyLog {
    pub follow: Option<WalletFollow>,
    pub entries: Vec<CopyLogEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopyReferralOffer {
    pub offer: Option<bool>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopyReferralAttach {
    pub attached: Option<bool>,
}

/// One item of an account batch; `key` is the agent id or slug.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BatchOutcome {
    pub key: Option<String>,
    pub ok: Option<bool>,
    pub result: Option<serde_json::Value>,
    pub error_code: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BatchResult {
    pub total: Option<u32>,
    pub succeeded: Option<u32>,
    pub failed: Option<u32>,
    pub items: Vec<BatchOutcome>,
}

// ---------------------------------------------------------------------------
// The self-custody loop (0.7.0)
// ---------------------------------------------------------------------------

/// An UNSIGNED build for the key owner's wallet. The fields the prepare
/// routes share are named; `extra` keeps the rest of the body.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Prepared {
    pub unsigned_tx_b64: Option<String>,
    /// The reopen leg's transaction.
    pub open_tx_b64: Option<String>,
    pub recent_blockhash: Option<String>,
    pub last_valid_block_height: Option<u64>,
    pub dex: Option<String>,
    pub pool_address: Option<String>,
    pub position_address: Option<String>,
    pub current_position: Option<String>,
    pub new_position_address: Option<String>,
    pub new_lower_bin_id: Option<i32>,
    pub new_upper_bin_id: Option<i32>,
    pub fee_event_ids: Vec<String>,
    pub draft_event_ids: Vec<String>,
    /// A Meteora DAMM v2 open: the position NFT's mint. Whoever holds the NFT
    /// owns the position.
    pub position_nft_mint: Option<String>,
    /// Ponk's fee on the LP fees a claim or withdraw collects, per leg, for
    /// the review. `None` when the transaction collects no fees.
    pub fee: Option<serde_json::Value>,
    /// A Meteora DAMM v2 withdraw: whether it also closes the position and
    /// returns its rent. A position holding vested or locked liquidity, or on
    /// a pool with a farming reward, cannot be closed; its liquidity and fees
    /// still come out.
    pub closes_position: Option<bool>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// What a mark call recorded; which fields are set depends on the route.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MarkedTx {
    pub tx_id: Option<String>,
    pub pnl_delta_usd: Option<String>,
    pub fee_events_confirmed: Option<u64>,
    pub agent_id: Option<String>,
    pub position_address: Option<String>,
    pub updated: Option<u64>,
    pub status: Option<String>,
    pub confirmed: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct StrandedPositions {
    pub positions: Vec<serde_json::Value>,
    pub total_rent_lamports: Option<u64>,
}

// ---------------------------------------------------------------------------
// Calls, push, cards, privacy, logs, Telegram, ranking (0.7.0)
// ---------------------------------------------------------------------------

/// What a call on a token would attach.
///
/// The API answers camelCase, read as such from 0.16.0 on (0.15.0 left the
/// multi-word fields `None`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CallPreview {
    /// `solana`, or the EVM chain the token is on (then `mint` is its CAIP
    /// id, also when the request named a pool).
    pub chain: Option<String>,
    /// Where an EVM token's price came from. `None` on Solana.
    pub price_source: Option<String>,
    pub mint: Option<String>,
    pub symbol: Option<String>,
    pub price_usd: Option<f64>,
    pub wallet: Option<String>,
    pub attached: Option<serde_json::Value>,
    pub has_position: Option<bool>,
    pub position_usd: Option<f64>,
    pub min_position_usd: Option<f64>,
    /// False when the position is priced and under `min_position_usd`:
    /// posting would be refused.
    pub clears_floor: Option<bool>,
    /// When the next call is allowed; `None` when one is allowed now.
    pub next_allowed_at: Option<String>,
}

/// A call; `attached` is the position the server read from chain.
///
/// In the Calls feed `source` is `ponk` (posted on Ponk, with `caller`) or
/// `x` (a tracked X account's first mention, with `account`, `post_id` and
/// `url`). On an EVM call `mint` is a CAIP token id, `mcap_usd` and
/// `mcap_now_usd` are `None` (the EVM boards state no market cap) and
/// `price_source` says where the price came from. `auto` is true for a call
/// created from a confirmed buy through Ponk's swap, which runs on Solana, so
/// a call on an EVM token is always posted by hand. `status` is `open` or
/// `closed`.
///
/// The API answers camelCase, read as such from 0.16.0 on (0.15.0 left the
/// multi-word fields `None`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Call {
    pub id: Option<String>,
    pub source: Option<String>,
    pub caller: Option<serde_json::Value>,
    pub account: Option<serde_json::Value>,
    pub post_id: Option<String>,
    pub url: Option<String>,
    /// `solana`, or the EVM chain the token is on.
    pub chain: Option<String>,
    /// `chainlink`, `onchain_pool`, `coingecko`, `defillama` or
    /// `dexscreener` on an EVM token; `None` on Solana.
    pub price_source: Option<String>,
    pub mint: Option<String>,
    pub symbol: Option<String>,
    pub text: Option<String>,
    pub at: Option<String>,
    pub price_usd: Option<f64>,
    pub mcap_usd: Option<f64>,
    pub price_now_usd: Option<f64>,
    pub mcap_now_usd: Option<f64>,
    pub multiple_now: Option<f64>,
    pub multiple_1h: Option<f64>,
    pub multiple_24h: Option<f64>,
    pub peak_multiple: Option<f64>,
    pub peak_at: Option<String>,
    pub auto: Option<bool>,
    pub status: Option<String>,
    pub realized_pnl_usd: Option<f64>,
    pub closed_at: Option<String>,
    pub attached: Option<serde_json::Value>,
}

/// `GET /public/calls`: a page of the Calls feed, newest first. Pass
/// `next_before` back as `before`; it is `None` at the end.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CallsFeed {
    pub calls: Vec<Call>,
    pub next_before: Option<String>,
    /// The chain ids this page covers.
    pub chains: Vec<String>,
}

/// `GET /public/calls/callers`: the callers board. `callers` are kept as
/// JSON; under a chain filter a caller's record is their calls on it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CallersBoard {
    pub days: Option<i64>,
    pub callers: Vec<serde_json::Value>,
    /// The chain ids the board is computed over.
    pub chains: Vec<String>,
    pub computed_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PushSettings {
    pub enabled: Option<bool>,
    pub prefs: Option<serde_json::Value>,
    pub devices: Option<i64>,
    pub this_device: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PushTest {
    pub delivered: Option<u32>,
}

/// A share card's saved look (the PnL card or the referral card).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CardLook {
    pub prefs: Option<serde_json::Value>,
    pub saved: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LeaderboardPrivacy {
    pub privacy: Option<serde_json::Value>,
    pub saved: Option<bool>,
    pub creator_handle: Option<String>,
    pub wallet: Option<String>,
    pub owner_key: Option<String>,
    pub named_key: Option<String>,
    pub anon_key: Option<String>,
    pub agents: Option<i64>,
    pub agents_hidden: Option<i64>,
}

/// The body of [`crate::Client::set_leaderboard_privacy`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct PrivacyRequest {
    pub visible: bool,
    pub show_name: bool,
    pub show_wallet: bool,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentVisibility {
    pub hidden: Option<bool>,
}

/// Rows hidden from the activity log. The fund ledger is never deleted.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LogsCleared {
    pub deleted: Option<u64>,
    pub hidden: Option<u64>,
    pub cleared_before: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TelegramStatus {
    pub linked: Option<bool>,
    pub telegram_username: Option<String>,
    pub linked_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TelegramShared {
    pub sent: Option<bool>,
}

/// The body of [`crate::Client::rank_presets`].
#[derive(Debug, Clone, Default, Serialize)]
pub struct RankRequest {
    /// `meteora_dlmm`, `orca` or `raydium`.
    pub dex: String,
    pub pool: String,
    /// 7, 14, 30 or 90 (default 30).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_days: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capital_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_mine: Option<bool>,
}

/// Every wizard preset (and your saved models) replayed by the site's Plot
/// engine on one pool's window, ranked by net result. The row shape is the
/// site ranker's; `extra` keeps everything else it sent.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PresetRank {
    pub rows: Vec<serde_json::Value>,
    pub reasons: Option<serde_json::Value>,
    pub cached: Option<bool>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

// --------------------------------------------------------------------------
// Mandates and the exit-to-SOL setting (0.9.0)
// --------------------------------------------------------------------------

/// One autonomous agent's mandate on the [`Mandates`] list. `state` is
/// `active`, `expiring`, `expired` or `none`; `renew_url` opens this agent's
/// renewal with its previous terms preselected.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MandateRow {
    pub agent_id: Option<String>,
    pub name: Option<String>,
    pub state: Option<String>,
    /// RFC 3339, or `null` when the agent never signed one.
    pub expires_at: Option<serde_json::Value>,
    pub seconds_remaining: Option<i64>,
    pub renew_url: Option<String>,
}

/// Every autonomous agent's mandate, the ones that need renewing first.
///
/// `renew_all_url` is the one page where your wallet signs every renewal in
/// turn, `None` when nothing needs it. Reads only: a mandate is never extended
/// without your wallet's signature.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Mandates {
    pub expiring_within_days: Option<i64>,
    pub needs_renewal: Option<i64>,
    pub renew_all_url: Option<String>,
    pub rows: Option<Vec<MandateRow>>,
}

/// An agent's exit-to-SOL setting (`/v1/agents/{id}/exit-to-sol`).
///
/// `exit_to_sol` true (the default): the agent's exits, the ones you start and
/// the ones its own stops trigger, swap leftover tokens to SOL with ponk's
/// swap fee. False: tokens are kept as they are. `fee_line` is the
/// sentence every exit confirm shows.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ExitToSol {
    pub agent_id: Option<String>,
    pub exit_to_sol: Option<bool>,
    pub fee_line: Option<String>,
}

// --------------------------------------------------------------------------
// The copilot (0.8.0)
// --------------------------------------------------------------------------

/// What ponk's closed grammar read from one sentence.
///
/// `ok` true carries `intent` and `echo`, the intent restated for the user to
/// confirm. `ok` false carries `refusal` (a `code`, a sentence, the words not
/// understood and example sentences that do parse). No language model runs
/// anywhere.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopilotParse {
    pub ok: Option<bool>,
    pub intent: Option<serde_json::Value>,
    pub echo: Option<String>,
    pub refusal: Option<serde_json::Value>,
}

/// A plan's 30 day replay. `state` is `idle`, `running` or `done`.
///
/// `result` (when done) holds per-leg `legs` and fleet `totals` with
/// `net_pnl_usd`, `hold_pnl_usd` and `net_vs_hold_usd` side by side, plus
/// `statement`. It is one past window, not a forecast.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopilotReplay {
    pub state: Option<String>,
    pub done: Option<i64>,
    pub total: Option<i64>,
    pub result: Option<serde_json::Value>,
}

/// A plan: `state` is `building`, `ready`, `refused` or `expired`.
///
/// `plan` (when ready) is the server's plan verbatim. A `refusal` carries a
/// `code`, a sentence and, for an unverified or ambiguous token, the
/// `suggestions` to disambiguate with a mint. `can_start` is true only for a
/// ready start plan with at least one leg whose 30 day replay is done.
/// `poll_after_ms` is set while something is still moving.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopilotPlan {
    pub plan_id: Option<String>,
    pub state: Option<String>,
    pub progress: Option<String>,
    pub text: Option<String>,
    pub created_at: Option<String>,
    pub expires_in_secs: Option<i64>,
    pub plan: Option<serde_json::Value>,
    pub refusal: Option<serde_json::Value>,
    pub replay: Option<CopilotReplay>,
    pub can_start: Option<bool>,
    pub poll_after_ms: Option<i64>,
    pub signed_in: Option<bool>,
}

/// What a start created and what is left for your wallet to sign.
///
/// `created` is the create batch (one item per leg). `funding` is the UNSIGNED
/// funding plan, `None` when nothing could be funded (then `next` says why).
/// `sign_url` is the ponk.exchange page that signs the funding and then each
/// mandate in `mandate_queue`. NOTHING MOVES until your wallet signs.
/// `already_started` true means the plan was started before.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopilotStart {
    pub fleet_id: Option<String>,
    pub already_started: Option<bool>,
    pub created: Option<FleetBatch>,
    pub funding: Option<FundPlan>,
    pub mandate_queue: Vec<String>,
    pub sign_url: Option<String>,
    pub next: Option<String>,
    pub funding_state: Option<serde_json::Value>,
}

/// One fleet. `status` is `active`, `stopping` or `stopped`. `kind` is `lp`,
/// or `perp` for a fleet of Perpetuals agents: a fleet is one kind, never both.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopilotFleetSummary {
    pub id: Option<String>,
    pub kind: Option<String>,
    pub intent_text: Option<String>,
    pub status: Option<String>,
    pub agents: Option<i64>,
    pub stop_drawdown_pct: Option<f64>,
    pub stop_armed: Option<bool>,
    pub stop_reason: Option<String>,
    pub stop_batch_id: Option<String>,
    pub breach_count: Option<i64>,
    pub last_eval: Option<serde_json::Value>,
    pub last_eval_at: Option<String>,
    pub stopped_at: Option<String>,
    pub created_at: Option<String>,
}

/// A fleet live: totals, the stop evaluated now, and every agent.
///
/// `totals` carries value, cost basis and PnL over the same in-market agents
/// the fleet stop counts, each `None` (never zero) when it cannot be valued.
/// `stop_now` is the fleet stop evaluated on this read. `exit` (once the fleet
/// is stopping) names every agent whose exit failed. `funding` is what the
/// fleet still needs from your wallet.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopilotFleet {
    pub fleet: Option<CopilotFleetSummary>,
    pub stop_now: Option<serde_json::Value>,
    pub totals: Option<serde_json::Value>,
    pub rows: Vec<FleetRow>,
    pub missing_agents: Vec<String>,
    pub as_of: Option<String>,
    pub poll_after_ms: Option<i64>,
    pub exit: Option<serde_json::Value>,
    pub funding: Option<serde_json::Value>,
    /// `lp` or `perp`.
    pub kind: Option<String>,
    /// A Perpetuals fleet: every agent and the totals (`rows` is then empty).
    pub perp: Option<PerpFleet>,
}

// --------------------------------------------------------------------------
// People and the social graph (0.10.0)
// --------------------------------------------------------------------------

/// A Ponk account as other people see it.
///
/// `key` is its profile link (`/u/<key>`): the @handle, a shown wallet, or a
/// `t-<owner_key>` tag for a public account with neither. `None` for a private
/// account. `usd_hidden` is true when the owner shows sizes and PnL as
/// percentages only.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Person {
    pub key: Option<String>,
    pub owner_key: Option<String>,
    pub name: Option<String>,
    pub handle: Option<String>,
    pub display_name: Option<String>,
    pub wallet: Option<String>,
    pub avatar_version: Option<i64>,
    pub is_public: Option<bool>,
    pub usd_hidden: Option<bool>,
    /// On a followers or following list: when the follow started.
    pub followed_at: Option<String>,
}

/// A public profile (`/u/<key>`). Every claimed @handle and every /r/ code
/// opens one. A private account's profile carries only its handle, bio, X and
/// picture: no agents, no wallet, no figures. `social` holds the follower and
/// following counts.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub key: Option<String>,
    pub label: Option<String>,
    pub is_public: Option<bool>,
    pub owner_key: Option<String>,
    pub handle: Option<String>,
    pub display_name: Option<String>,
    pub wallet: Option<String>,
    pub wallet_verified: Option<bool>,
    pub bio: Option<String>,
    pub x_handle: Option<String>,
    pub avatar_version: Option<i64>,
    pub joined: Option<String>,
    pub agents: Option<Vec<serde_json::Value>>,
    pub agents_unavailable: Option<String>,
    pub min_rank_days: Option<i64>,
    pub activity: Option<Vec<serde_json::Value>>,
    pub social: Option<serde_json::Value>,
}

/// Followers or following of one person. Private accounts are counted in
/// `private_count`, never listed. `hidden` is true when the list belongs to a
/// private account, so only `total` is shown. Page with `next_cursor`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PeopleList {
    pub people: Option<Vec<Person>>,
    pub private_count: Option<i64>,
    pub total: Option<i64>,
    pub next_cursor: Option<String>,
    pub hidden: Option<bool>,
}

/// One person a search found, with their follower count. Carries the same
/// fields as [`Person`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SearchHit {
    pub key: Option<String>,
    pub owner_key: Option<String>,
    pub name: Option<String>,
    pub handle: Option<String>,
    pub display_name: Option<String>,
    pub wallet: Option<String>,
    pub avatar_version: Option<i64>,
    pub is_public: Option<bool>,
    pub usd_hidden: Option<bool>,
    pub followed_at: Option<String>,
    pub followers: Option<i64>,
}

/// A page of a people search. `next_cursor` is `None` on the last page.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PeopleSearch {
    pub people: Option<Vec<SearchHit>>,
    pub next_cursor: Option<String>,
}

/// Someone to follow. `reason` is the strongest reason as one line; `reasons`
/// holds every one, strongest first, each `{"kind", "text"}`. Carries the same
/// fields as [`Person`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RecommendedPerson {
    pub key: Option<String>,
    pub owner_key: Option<String>,
    pub name: Option<String>,
    pub handle: Option<String>,
    pub display_name: Option<String>,
    pub wallet: Option<String>,
    pub avatar_version: Option<i64>,
    pub is_public: Option<bool>,
    pub usd_hidden: Option<bool>,
    pub followed_at: Option<String>,
    pub followers: Option<i64>,
    pub reason: Option<String>,
    pub reasons: Option<Vec<serde_json::Value>>,
}

/// Who to follow, strongest first, and `basis`: the signals ranked.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Recommendations {
    pub people: Option<Vec<RecommendedPerson>>,
    pub basis: Option<String>,
}

/// Your follow of one person. `private` is true when they are private: nothing
/// they do is shown until they go public.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FollowState {
    pub key: Option<String>,
    pub following: Option<bool>,
    pub followers: Option<i64>,
    pub notify_telegram: Option<bool>,
    pub notify_push: Option<bool>,
    pub muted: Option<bool>,
    pub private: Option<bool>,
    /// How many accounts the person follows, read with `followers`.
    pub following_count: Option<i64>,
    /// You after this change, with your own counts.
    pub viewer: Option<ViewerCounts>,
}

/// You, as a list row, with your own `followers` and `following`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ViewerCounts {
    #[serde(flatten)]
    pub person: Person,
    pub followers: Option<i64>,
    pub following: Option<i64>,
}

/// One account you follow. Carries the same fields as [`Person`], plus your
/// notification switches for them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MyFollow {
    pub key: Option<String>,
    pub owner_key: Option<String>,
    pub name: Option<String>,
    pub handle: Option<String>,
    pub display_name: Option<String>,
    pub wallet: Option<String>,
    pub avatar_version: Option<i64>,
    pub is_public: Option<bool>,
    pub usd_hidden: Option<bool>,
    pub followed_at: Option<String>,
    pub notify_telegram: Option<bool>,
    pub notify_push: Option<bool>,
    pub muted: Option<bool>,
    pub last_active_at: Option<String>,
}

/// Everyone you follow (private accounts included) plus the shared agents you
/// follow one by one, by slug.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MyFollowing {
    pub people: Option<Vec<MyFollow>>,
    pub agents: Option<Vec<String>>,
}

/// What Copy does for a feed row or position: `agent` (copy the shared agent's
/// config), `mirror` (Copy LP the wallet), `open_same` (one open of the same
/// pool and range), `trade` (open the token) or `none`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CopyAction {
    pub mode: Option<String>,
    pub slug: Option<String>,
    pub wallet: Option<String>,
    pub venue: Option<String>,
    pub pool: Option<String>,
    pub mint: Option<String>,
    pub range_lo: Option<f64>,
    pub range_hi: Option<f64>,
    pub edge_lo: Option<i64>,
    pub edge_hi: Option<i64>,
}

/// One row of the Following feed or a person's activity: an agent open,
/// rebalance or exit, a manual LP move, a call, or a swap (only when the owner
/// shares swaps). `size_usd` and `pnl_usd` are `None` when the owner hides
/// dollars (`usd_hidden`); `size_rounded` and `time_rounded` say a figure was
/// coarsened to protect a hidden wallet.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ActivityRow {
    pub id: Option<i64>,
    pub kind: Option<String>,
    /// Who did it.
    pub actor: Option<Person>,
    /// The verb the site prints ("Opened", "Exited", ...).
    pub verb: Option<String>,
    pub agent_slug: Option<String>,
    pub call_id: Option<String>,
    pub venue: Option<String>,
    pub pool: Option<String>,
    pub token_x_mint: Option<String>,
    pub token_y_mint: Option<String>,
    pub range_lo: Option<f64>,
    pub range_hi: Option<f64>,
    pub range_width_pct: Option<f64>,
    pub size_usd: Option<f64>,
    pub size_rounded: Option<bool>,
    pub pnl_usd: Option<f64>,
    pub pnl_pct: Option<f64>,
    pub usd_hidden: Option<bool>,
    pub unavailable: Option<String>,
    pub position: Option<String>,
    pub signature: Option<String>,
    pub count: Option<i64>,
    pub first_at: Option<String>,
    pub at: Option<String>,
    pub time_rounded: Option<bool>,
    pub copy: Option<CopyAction>,
    /// The pair named for display.
    pub token_x: Option<TokenLabel>,
    pub token_y: Option<TokenLabel>,
    /// The call on a call row.
    pub call: Option<Call>,
}

/// A page of activity, newest first. For your Following feed `following` and
/// `following_private` count the people you follow and how many of them are
/// private (their rows never appear). Page with `next_cursor`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SocialFeed {
    pub rows: Option<Vec<ActivityRow>>,
    pub next_cursor: Option<String>,
    pub following: Option<i64>,
    pub following_private: Option<i64>,
}

/// One open position on a person's profile, from an agent (`source` `agent`)
/// or a manual LP (`lp`), on Meteora, Orca or Raydium.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OpenPosition {
    pub source: Option<String>,
    pub agent_slug: Option<String>,
    pub venue: Option<String>,
    pub pool: Option<String>,
    pub token_x_mint: Option<String>,
    pub token_y_mint: Option<String>,
    pub value_usd: Option<f64>,
    pub value_rounded: Option<bool>,
    pub pnl_usd: Option<f64>,
    pub pnl_pct: Option<f64>,
    pub in_range: Option<bool>,
    pub position: Option<String>,
    pub copy: Option<CopyAction>,
}

/// A person's open positions. `scope` is `all`, `shared_agents` (agents shared
/// by link only) or `private` (nothing listed).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PersonPositions {
    pub positions: Option<Vec<OpenPosition>>,
    pub scope: Option<String>,
}

/// One person on the people board. `rank` is `None` with an `unranked_reason`
/// (for example under $100 deployed in the window).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PersonBoardRow {
    pub rank: Option<i64>,
    pub person: Option<Person>,
    pub pnl_usd: Option<f64>,
    pub roi_pct: Option<f64>,
    pub vs_hodl_pct: Option<f64>,
    pub fees_earned_usd: Option<f64>,
    pub drawdown_pct: Option<f64>,
    pub positions: Option<i64>,
    pub followers: Option<i64>,
    pub usd_hidden: Option<bool>,
    pub unranked_reason: Option<String>,
}

/// The people board: Ponk accounts ranked over `window` (`24h`, `7d`, `30d`)
/// by `sort` (`pnl`, `roi`, ...). `basis` says what the figures cover.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PeopleBoard {
    pub window: Option<String>,
    pub sort: Option<String>,
    pub rows: Option<Vec<PersonBoardRow>>,
    pub basis: Option<String>,
}

/// The privacy switches. Since 2026-10-29 every Ponk account is public, so the
/// server reads this body, ignores it and answers the public state.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PrivacySettings {
    pub is_public: Option<bool>,
    pub show_wallet: Option<bool>,
    pub show_usd: Option<bool>,
    pub share_swaps: Option<bool>,
    pub rank_anon: Option<bool>,
}

/// Your privacy: the switches (`settings`), whether the one-time prompt is due
/// (`needs_ack`), and what a row of yours carries right now (`profile_key`,
/// `owner_key`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Privacy {
    pub settings: Option<PrivacySettings>,
    pub saved: Option<bool>,
    pub activity_ack: Option<bool>,
    pub needs_ack: Option<bool>,
    pub creator_handle: Option<String>,
    pub handle: Option<String>,
    pub wallet: Option<String>,
    pub owner_key: Option<String>,
    pub named_key: Option<String>,
    pub anon_key: Option<String>,
    pub profile_key: Option<String>,
    pub avatar_version: Option<i64>,
    pub agents: Option<i64>,
    pub agents_hidden: Option<i64>,
    pub visible: Option<bool>,
    pub show_name: Option<bool>,
    pub show_wallet: Option<bool>,
    pub display_name: Option<String>,
}

// --------------------------------------------------------------------------
// Wallet Tracker PnL and tracked LPs, X account cards, Top calls (0.10.0)
// --------------------------------------------------------------------------

/// Trading PnL per token for any wallet, from its swaps. `tokens` rows carry
/// buys, sells, cost, proceeds, realized and unrealized PnL. Unpriced values
/// are `None`, never zero.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletPnl {
    pub address: Option<String>,
    pub tokens: Option<Vec<serde_json::Value>>,
    pub summary: Option<serde_json::Value>,
    pub sol_usd: Option<f64>,
    pub balances_read: Option<bool>,
    pub transactions_read: Option<i64>,
    pub read_at: Option<String>,
}

/// One open LP position of a tracked wallet: `wallet` (address, label, source)
/// and `position` (venue, pool, range, value, fees and PnL).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TrackedLp {
    pub wallet: Option<serde_json::Value>,
    pub position: Option<serde_json::Value>,
}

/// Open LP positions of the curated wallets on Meteora, Orca and Raydium. Only
/// wallets with an LP move in the last 30 days are read.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TrackedLps {
    pub scope: Option<String>,
    pub rows: Option<Vec<TrackedLp>>,
    pub total: Option<i64>,
    pub wallets_read: Option<i64>,
    pub wallets_failed: Option<i64>,
    pub wallets_lp_active: Option<i64>,
    pub read_at: Option<String>,
}

/// One X account's caller card over `days`: calls, priced and scored calls,
/// median 1h and 24h multiples, best, hit rate, median peak, 2x rate, first
/// calls, posting rate, median detection latency, rank and recent calls.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct XAccountCard {
    pub days: Option<i64>,
    pub account: Option<serde_json::Value>,
    pub calls: Option<i64>,
    pub priced_calls: Option<i64>,
    pub median1h: Option<f64>,
    pub median24h: Option<f64>,
    pub best: Option<f64>,
    pub hit_rate: Option<f64>,
    pub scored24h: Option<i64>,
    pub median_peak: Option<f64>,
    /// The 2x rate, served as `x2Rate`.
    pub x2_rate: Option<f64>,
    pub peaked: Option<i64>,
    pub ranked: Option<bool>,
    pub first_calls: Option<i64>,
    pub posts24h: Option<i64>,
    pub median_latency_secs: Option<i64>,
    pub rank: Option<i64>,
    pub recent: Option<Vec<serde_json::Value>>,
    pub computed_at: Option<String>,
}

/// The best calls of the last `days`, Ponk and X, ranked by their multiple
/// since the call, computed from real prices.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TopCalls {
    pub days: Option<i64>,
    pub calls: Option<Vec<serde_json::Value>>,
    /// The chain ids this answer covers.
    pub chains: Vec<String>,
    pub computed_at: Option<String>,
}

// --------------------------------------------------------------------------
// Pool history (0.14.0)
// --------------------------------------------------------------------------

/// One bucket at least one source has a figure for. A field no source has
/// for this bucket is `None`, never zero.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolHistoryPoint {
    /// Bucket open, unix seconds (UTC aligned).
    pub ts: Option<i64>,
    /// Bucket open, RFC 3339.
    pub date: Option<String>,
    pub volume_usd: Option<f64>,
    /// Every swap fee paid in the bucket, protocol share included.
    pub fees_usd: Option<f64>,
    /// The part of `fees_usd` that reached liquidity providers.
    pub lp_fees_usd: Option<f64>,
    /// The protocol's (and on Raydium the fund's) part of `fees_usd`.
    pub protocol_fees_usd: Option<f64>,
    /// Percent of volume paid as fees in the bucket.
    pub fee_rate_pct: Option<f64>,
    pub tvl_usd: Option<f64>,
}

/// Buckets a source returned that the route deliberately did not serve.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolHistoryOmitted {
    /// Buckets that closed before the pool was created.
    pub before_pool_created: Option<u32>,
    /// Meteora datapi rows with no volume and no fees: the datapi zero fills,
    /// so such a row cannot be told apart from a gap.
    pub no_recorded_activity: Option<u32>,
}

/// The span a pool history covers, `[from, to)` in unix seconds, bucket
/// aligned. `to` is the open of the in-progress bucket, which is never
/// served.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolHistoryWindow {
    pub bucket_secs: Option<i64>,
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub from_iso: Option<String>,
    pub to_iso: Option<String>,
    pub buckets_in_window: Option<u32>,
    /// How many buckets carry a point. The rest are absent.
    pub buckets_served: Option<u32>,
    pub omitted: Option<PoolHistoryOmitted>,
    /// When the venue says the pool was created, unix seconds; `None` when it
    /// does not say.
    pub pool_created_at: Option<i64>,
}

/// How one field's figures were obtained.
///
/// `status` is `ok` (read as published), `derived` (plain arithmetic on read
/// figures; `detail` states it), `not_published` (no source has it for this
/// venue at this resolution, so every point carries `None`), `unavailable`
/// (the source failed this time) or `busy` (ponk's budget for the source is
/// spent this minute; ask again shortly).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolHistorySource {
    pub status: Option<String>,
    /// `meteora_datapi`, `geckoterminal`, `orca_api` or `raydium_api`;
    /// `None` when nothing was read.
    pub source: Option<String>,
    pub detail: Option<String>,
}

/// Where each series field of a pool history came from.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolHistorySources {
    pub volume_usd: Option<PoolHistorySource>,
    pub fees_usd: Option<PoolHistorySource>,
    pub lp_fees_usd: Option<PoolHistorySource>,
    pub protocol_fees_usd: Option<PoolHistorySource>,
    pub fee_rate_pct: Option<PoolHistorySource>,
    pub tvl_usd: Option<PoolHistorySource>,
}

/// The pool as its venue describes it now, next to the series.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolHistoryCurrent {
    pub tvl_usd: Option<f64>,
    /// The fee tier (Orca, Raydium) or the base half of the fee (Meteora).
    pub base_fee_pct: Option<f64>,
    /// Whether the fee moves with volatility; `None` when the venue states
    /// nothing.
    pub fee_is_dynamic: Option<bool>,
    /// Percent of each fee that reaches LPs.
    pub lp_share_pct: Option<f64>,
    pub source: Option<String>,
}

/// The LVR edge NOW, never a bucket's: ponk stores no past readings.
///
/// `status` is `measured`, `unmeasured` (inputs too thin to read),
/// `not_measured_recently` (nothing measured this pool in the last ten
/// minutes; `GET /pools/{dex}/{address}/edge` measures it) or `unavailable`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolHistoryEdge {
    pub status: Option<String>,
    /// `pays`, `thin` or `bleeds` when measured.
    pub verdict: Option<String>,
    /// The engine's reading as sent (`r_min`, `binding_window_secs`,
    /// `windows`).
    pub reading: Option<serde_json::Value>,
    pub admit_r: Option<f64>,
    /// When the reading was taken, unix seconds.
    pub measured_at: Option<i64>,
}

/// One pool's volume, fees, fee rate and TVL per day or hour
/// (`GET /public/pools/{dex}/{address}/history`).
///
/// Every per-bucket figure is proxied from the venue's own data API or
/// GeckoTerminal, or derived from proxied figures by plain arithmetic, and
/// `sources` says which per field. A bucket no source has a figure for is not
/// in `points` at all; nothing is zero filled or interpolated. `points` are
/// oldest first. `dex` is `meteora_dlmm`, `orca` or `raydium`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolHistory {
    pub dex: Option<String>,
    pub pool: Option<String>,
    /// `day` or `hour`.
    pub resolution: Option<String>,
    pub window: Option<PoolHistoryWindow>,
    pub sources: Option<PoolHistorySources>,
    pub points: Vec<PoolHistoryPoint>,
    pub current: Option<PoolHistoryCurrent>,
    pub edge: Option<PoolHistoryEdge>,
    /// When this answer was assembled, unix seconds. A cached answer keeps
    /// the time it was assembled.
    pub generated_at: Option<i64>,
}

// --------------------------------------------------------------------------
// Pool market lists (0.13.0)
// --------------------------------------------------------------------------

/// One token leg of a pool-board row.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BoardToken {
    pub address: Option<String>,
    pub symbol: Option<String>,
    /// On the venue's verified list. Absent means "not said", never "no".
    pub verified: Option<bool>,
}

/// One Meteora DLMM pool on the board (`GET <web>/pools/board`). Every figure
/// is the venue's own; `None` is "not reported", never zero.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BoardPool {
    pub address: Option<String>,
    pub name: Option<String>,
    pub token_x: Option<BoardToken>,
    pub token_y: Option<BoardToken>,
    pub bin_step: Option<u16>,
    pub base_fee_pct: Option<f64>,
    pub dynamic_fee_pct: Option<f64>,
    pub tvl_usd: Option<f64>,
    pub volume_24h_usd: Option<f64>,
    pub fees_24h_usd: Option<f64>,
    pub is_blacklisted: Option<bool>,
    /// Epoch milliseconds of the pool's creation, where the venue reports it.
    pub created_at: Option<i64>,
    /// The launchpad the pool's token came from, where the venue tags one.
    pub launchpad: Option<String>,
}

/// The pool board: which Meteora pools the app's list ASKS FOR under each
/// view, not a re-sort of one page. See [`Client::hot_pools`].
///
/// [`Client::hot_pools`]: crate::Client::hot_pools
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PoolBoard {
    pub pools: Vec<BoardPool>,
}

/// One token leg of a Discover opportunity row, with its risk reads. A `None`
/// means the source did not say, never a substituted figure.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OppToken {
    pub mint: Option<String>,
    pub symbol: Option<String>,
    pub verified: Option<bool>,
    pub holders: Option<i64>,
    /// True when the freeze authority is revoked.
    pub freeze_authority_disabled: Option<bool>,
    /// True when the mint authority is revoked.
    pub mint_authority_disabled: Option<bool>,
    /// Owned by the Token-2022 program.
    #[serde(rename = "token2022")]
    pub token_2022: Option<bool>,
    /// A tokenized stock.
    pub stock: Option<bool>,
    pub logo_uri: Option<String>,
    /// Share of supply held by the top holders, percent.
    pub top_holders_pct: Option<f64>,
    pub price_usd: Option<f64>,
    #[serde(rename = "change1h")]
    pub change_1h: Option<f64>,
    #[serde(rename = "change24h")]
    pub change_24h: Option<f64>,
    /// Distinct traders of the token in the last hour, every venue.
    #[serde(rename = "traders1h")]
    pub traders_1h: Option<i64>,
    #[serde(rename = "buyVolume1h")]
    pub buy_volume_1h: Option<f64>,
    #[serde(rename = "sellVolume1h")]
    pub sell_volume_1h: Option<f64>,
    /// Epoch milliseconds of the token's first pool.
    pub created_at: Option<i64>,
}

/// One pool on the Discover board: Meteora DLMM, Meteora DAMM v2, Orca
/// Whirlpools or Raydium CLMM. `volume` and `fees` are USD keyed by window
/// (`30m`, `1h`, `4h`, `24h`); a `None` inside is a window that venue does not
/// publish.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OppPool {
    /// `dex:address`.
    pub key: Option<String>,
    /// `meteora_dlmm`, `meteora_damm_v2`, `orca` or `raydium`.
    pub dex: Option<String>,
    pub address: Option<String>,
    pub x: Option<OppToken>,
    pub y: Option<OppToken>,
    /// Bin step (Meteora DLMM) or tick spacing (Orca, Raydium). `None` on
    /// Meteora DAMM v2, whose positions are shares of the pool, not ranges.
    pub bin_step: Option<u32>,
    /// The swap fee now, percent (base plus the live dynamic part on Meteora).
    pub fee_pct: Option<f64>,
    pub tvl: Option<f64>,
    pub created_at: Option<i64>,
    pub launchpad: Option<String>,
    pub volume: std::collections::BTreeMap<String, Option<f64>>,
    pub fees: std::collections::BTreeMap<String, Option<f64>>,
}

/// Which of the Discover board's upstreams answered. A `false` means that
/// source's rows are missing from this read, not that it has no pools.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OppSources {
    pub meteora: Option<bool>,
    pub orca: Option<bool>,
    pub raydium: Option<bool>,
    /// Meteora DAMM v2.
    #[serde(rename = "dammV2")]
    pub damm_v2: Option<bool>,
    pub tokens: Option<bool>,
}

/// The Discover board (`GET <web>/discover/feed`): LP opportunities across
/// every live venue, with per-source health in `ok`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OppBoard {
    /// Epoch ms, server clock: when the oldest board question was read.
    pub as_of: Option<i64>,
    /// Epoch ms, server clock: when the server answered.
    pub served_at: Option<i64>,
    pub pools: Vec<OppPool>,
    pub ok: Option<OppSources>,
}

/// One token leg of a DLMM pool-list row (`GET <api>/dex/dlmm/pools`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DlmmToken {
    pub address: Option<String>,
    pub symbol: Option<String>,
    pub name: Option<String>,
    pub decimals: Option<u8>,
    pub price_usd: Option<f64>,
    pub verified: Option<bool>,
}

/// One Meteora DLMM pool with its live venue metrics.
///
/// UNITS: the venue's `apr` is the 24h fee/TVL ratio as a percent PER DAY
/// (0.2158 means 0.22% a day); `apy` is the annualized figure. Reading `apr`
/// as annual was once a 365x error, so do not.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DlmmPool {
    pub address: Option<String>,
    pub name: Option<String>,
    pub token_x: Option<DlmmToken>,
    pub token_y: Option<DlmmToken>,
    pub bin_step: Option<u16>,
    pub base_fee_pct: Option<f64>,
    pub max_fee_pct: Option<f64>,
    pub protocol_fee_pct: Option<f64>,
    pub dynamic_fee_pct: Option<f64>,
    /// Price of token X in token Y, decimal-adjusted (UI price).
    pub current_price: Option<f64>,
    pub active_bin_id: Option<i32>,
    pub tvl_usd: Option<f64>,
    pub volume_24h_usd: Option<f64>,
    pub fees_24h_usd: Option<f64>,
    /// Cumulative volume over the 30m, 1h, 2h, 4h, 12h and 24h windows, USD.
    /// Empty when the venue does not report windows.
    pub volume_windows: Vec<f64>,
    /// The venue's own figure: percent per DAY, see the struct note.
    pub apr: Option<f64>,
    /// Annualized by the venue.
    pub apy: Option<f64>,
    pub reserve_x_amount: Option<f64>,
    pub reserve_y_amount: Option<f64>,
    pub has_farm: Option<bool>,
    pub is_blacklisted: Option<bool>,
    pub tags: Vec<String>,
}

/// One page of the venue's DLMM pool list.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DlmmPoolPage {
    pub pools: Vec<DlmmPool>,
    pub total: Option<u64>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub pages: Option<u32>,
}

/// One Server-Sent Event from a streaming endpoint.
///
/// `event` is the SSE event name and `data` the JSON payload the server sent
/// with it. On the social stream: `ready` ({}) arrives once when the stream
/// opens, `row` carries one social event as it happens, and `resync` ({}) asks
/// the client to reload from [`Client::live_feed`] because it may have missed
/// rows. Built by the client as events arrive, not decoded from one body.
///
/// [`Client::live_feed`]: crate::Client::live_feed
#[derive(Debug, Clone)]
pub struct StreamEvent {
    pub event: String,
    pub data: serde_json::Value,
}

#[cfg(test)]
mod live_shape_tests {
    use super::*;

    #[test]
    fn the_pool_boards_camel_case_keys_decode() {
        let b: PoolBoard = serde_json::from_str(
            r#"{"pools":[{"address":"P1","name":"SOL-USDC","tokenX":{"address":"So1","symbol":"SOL","verified":true},
                "tokenY":{"address":"EPj","symbol":"USDC","verified":true},"binStep":10,"baseFeePct":0.1,
                "dynamicFeePct":null,"tvlUsd":1200000.5,"volume24hUsd":340000.0,"fees24hUsd":812.4,
                "isBlacklisted":false,"createdAt":1761000000000,"launchpad":null}]}"#,
        )
        .unwrap();
        let p = &b.pools[0];
        assert_eq!(p.bin_step, Some(10));
        assert_eq!(p.volume_24h_usd, Some(340000.0));
        assert_eq!(p.fees_24h_usd, Some(812.4));
        assert_eq!(p.token_x.as_ref().unwrap().symbol.as_deref(), Some("SOL"));
        // A window the venue does not publish stays None, never zero.
        assert_eq!(p.dynamic_fee_pct, None);
    }

    #[test]
    fn the_discover_boards_windows_and_sources_decode() {
        let f: OppBoard = serde_json::from_str(
            r#"{"asOf":1761000000000,"servedAt":1761000005000,
                "pools":[{"key":"orca:W1","dex":"orca","address":"W1",
                  "x":{"mint":"So1","symbol":"SOL","verified":true,"token2022":false,"change1h":-0.4,
                       "traders1h":120,"buyVolume1h":5000.0,"sellVolume1h":4200.0,"topHoldersPct":12.5},
                  "y":{"mint":"EPj","symbol":"USDC"},
                  "binStep":4,"feePct":0.04,"tvl":2500000.0,"createdAt":null,"launchpad":null,
                  "volume":{"30m":1000.0,"1h":2100.0,"4h":null,"24h":48000.0},
                  "fees":{"30m":0.4,"1h":0.9,"4h":null,"24h":19.2}}],
                "ok":{"meteora":true,"orca":true,"raydium":false,"dammV2":true,"tokens":true}}"#,
        )
        .unwrap();
        let p = &f.pools[0];
        assert_eq!(p.dex.as_deref(), Some("orca"));
        assert_eq!(p.volume.get("24h"), Some(&Some(48000.0)));
        // Raydium did not answer this read: the flag says so, honestly.
        assert_eq!(p.volume.get("4h"), Some(&None));
        assert_eq!(f.ok.as_ref().unwrap().raydium, Some(false));
        assert_eq!(f.ok.as_ref().unwrap().damm_v2, Some(true));
        let x = p.x.as_ref().unwrap();
        assert_eq!(x.token_2022, Some(false));
        assert_eq!(x.change_1h, Some(-0.4));
        assert_eq!(x.buy_volume_1h, Some(5000.0));
    }

    #[test]
    fn a_dlmm_pool_page_decodes_with_the_venues_daily_apr_left_alone() {
        let page: DlmmPoolPage = serde_json::from_str(
            r#"{"pools":[{"address":"P1","name":"SOL-USDC","tokenX":{"address":"So1","symbol":"SOL",
                "name":"Solana","decimals":9,"priceUsd":150.2,"verified":true},
                "tokenY":{"address":"EPj","symbol":"USDC","name":"USD Coin","decimals":6,"priceUsd":1.0,"verified":true},
                "binStep":10,"baseFeePct":0.1,"maxFeePct":1.0,"protocolFeePct":5.0,"dynamicFeePct":0.02,
                "currentPrice":150.2,"activeBinId":123,"tvlUsd":1000000.0,"volume24hUsd":200000.0,
                "fees24hUsd":200.0,"volumeWindows":[1.0,2.0],"apr":0.02,"apy":7.5,
                "reserveXAmount":10.0,"reserveYAmount":1500.0,"hasFarm":false,"isBlacklisted":false,"tags":[]}],
                "total":5000,"page":1,"pageSize":50,"pages":100}"#,
        )
        .unwrap();
        assert_eq!(page.total, Some(5000));
        assert_eq!(page.page_size, Some(50));
        let p = &page.pools[0];
        // The venue's apr is percent per DAY. It decodes untouched.
        assert_eq!(p.apr, Some(0.02));
        assert_eq!(p.token_x.as_ref().unwrap().decimals, Some(9));
    }

    #[test]
    fn the_x_trackers_digit_suffixed_camel_case_keys_decode() {
        let t: XTrending = serde_json::from_str(
            r#"{"window":"1h","tokens":[{"mint":"M","symbol":"S","accounts1h":1,"accounts24h":2,
            "mentions24h":3,"lastAt":"2026-10-23T03:22:04Z","firstCall":{"handle":"h","screenName":"H",
            "postId":"9","url":"u","at":"2026-10-23T03:00:00Z","priceUsd":null,"mcapUsd":null},
            "priceUsd":1.5,"mcapUsd":null,"multiple":null}],"computedAt":"2026-10-23T04:00:00Z"}"#,
        )
        .unwrap();
        let tok = &t.tokens[0];
        assert_eq!((tok.accounts_1h, tok.accounts_24h, tok.mentions_24h), (Some(1), Some(2), Some(3)));
        assert_eq!(tok.first_call.as_ref().unwrap().post_id.as_deref(), Some("9"));
        assert!(tok.multiple.is_none());

        let s: XSource = serde_json::from_str(
            r#"{"name":"FxTwitter","state":"live","requests1h":5721,"rateLimited1h":0,"hotSecs":20}"#,
        )
        .unwrap();
        assert_eq!((s.requests_1h, s.rate_limited_1h, s.hot_secs), (Some(5721), Some(0), Some(20)));
    }

    #[test]
    fn a_feed_item_names_its_type() {
        let f: XFeed = serde_json::from_str(
            r#"{"items":[{"type":"post","key":"p:a:1","account":{"handle":"a","screenName":"A"},
            "post":{"id":"1","tokens":[{"mint":"M","symbol":null}],"metrics":{"views":3}}}],
            "nextBefore":null,"source":{"state":"live"}}"#,
        )
        .unwrap();
        let item = &f.items[0];
        assert_eq!(item.item_type.as_deref(), Some("post"));
        assert_eq!(item.post.as_ref().unwrap().tokens[0].mint.as_deref(), Some("M"));
        assert!(item.event.is_none());
    }

    #[test]
    fn the_week_flattens_identity_into_each_row() {
        let w: PonkillionairesWeek = serde_json::from_str(
            r#"{"weekStart":"2026-10-19T00:00:00Z","resetsAt":"2026-10-26T00:00:00Z",
            "prizes":[{"rank":1,"feeRatePct":2.0,"points":50000}],"minPeakUsd":250,"minRunningDays":3,
            "standings":[{"rank":1,"pnlUsd":41.5,"agents":2,"deployedUsd":900.0,"prize":null,
            "ownerKey":"k1","handle":null,"displayName":"kader","wallet":null}],
            "lastWeek":{"weekStart":"2026-10-12T00:00:00Z","settled":true,"winners":[]},
            "computedAt":"2026-10-23T04:00:00Z"}"#,
        )
        .unwrap();
        assert_eq!(w.min_peak_usd, Some(250));
        assert_eq!(w.prizes[0].fee_rate_pct, Some(2.0));
        assert_eq!(w.standings[0].display_name.as_deref(), Some("kader"));
        assert_eq!(w.last_week.unwrap().settled, Some(true));
    }

    #[test]
    fn activity_money_stays_a_string() {
        let a: AgentsActivity = serde_json::from_str(
            r#"{"events":[{"key":"k","kind":"compound","at":"2026-10-23T02:14:09Z","coarse":false,
            "dex":"meteora_dlmm","usd":"1.234567","usd_kind":"fees"}],"holding":7,
            "computed_at":"2026-10-23T04:10:05Z"}"#,
        )
        .unwrap();
        assert_eq!(a.holding, Some(7));
        assert_eq!(a.events[0].usd.as_deref(), Some("1.234567"));
    }

    #[test]
    fn the_referral_tier_and_ladder_decode() {
        let r: Referral = serde_json::from_str(
            r#"{"code":"abc","tier":{"current":2,"share_bps":2500,"referred_fees_usd":1500.0,
            "window_days":30,"next":{"tier":3,"min_fees_usd":5000,"share_bps":3000}},
            "programme":{"ladder":[{"tier":1,"min_fees_usd":0,"share_bps":2000},
            {"tier":2,"min_fees_usd":1000,"share_bps":2500},{"tier":3,"min_fees_usd":5000,"share_bps":3000}],
            "window_days":30}}"#,
        )
        .unwrap();
        let t = r.tier.unwrap();
        assert_eq!((t.current, t.share_bps), (Some(2), Some(2500)));
        assert_eq!(t.next.unwrap().min_fees_usd, Some(5000));
        let ladder: Vec<_> = r.programme.unwrap().ladder.iter().map(|s| s.share_bps).collect();
        assert_eq!(ladder, vec![Some(2000), Some(2500), Some(3000)]);
    }

    #[test]
    fn a_wallet_event_keeps_base_unit_amounts() {
        let f: WalletFeed = serde_json::from_str(
            r#"{"items":[{"key":"sig:a","signature":"a","kind":"buy","tokenMint":"M",
            "legs":[{"mint":"U","amount":"1000000","decimals":6,"dir":"out","usd":1.0}],
            "usd":1.0,"blockTime":"2026-10-23T04:00:00Z","seenAt":"2026-10-23T04:00:03Z","isBackfill":false,
            "wallet":{"address":"W","agentSlug":"abc123","source":"ponkillionaire"}}],
            "nextBefore":"1761192000000_42","source":{"state":"live","walletsFresh":1,"walletsTracked":2}}"#,
        )
        .unwrap();
        let e = &f.items[0];
        assert_eq!(e.token_mint.as_deref(), Some("M"));
        assert_eq!(e.legs[0].amount.as_deref(), Some("1000000"));
        assert_eq!(e.wallet.as_ref().unwrap().agent_slug.as_deref(), Some("abc123"));
        assert_eq!(f.source.unwrap().wallets_tracked, Some(2));
    }
}

// -- 0.17.0: one position shape, the registry, any wallet's value line -------

/// A token named for display: `symbol` and `logo` (a same-origin icon path
/// for a Solana mint on ponk.exchange), each `None` when not known.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TokenLabel {
    pub symbol: Option<String>,
    pub logo: Option<String>,
}

/// Why a figure is absent: `kind` is `not_on_venue`, `not_read` or
/// `unpriced`, and `why` the sentence.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Absence {
    pub kind: Option<String>,
    pub why: Option<String>,
}

/// A figure that is known, or absent for a stated reason. `state` is `known`
/// (then `value` is exact, and a known zero IS zero) or `absent` (then
/// `absence` says why; render a dash, never 0).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Observed {
    pub state: Option<String>,
    pub value: Option<String>,
    pub absence: Option<Absence>,
}

impl Observed {
    /// True when the figure was read.
    pub fn is_known(&self) -> bool {
        self.state.as_deref() == Some("known")
    }
}

/// What every position reports. `status` is `open` or `none`; each USD
/// figure is an [`Observed`] two-decimal string. `yield_usd` (LP fees
/// earned) stays known after an exit.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PositionSummary {
    pub status: Option<String>,
    pub value_usd: Observed,
    pub cost_basis_usd: Observed,
    pub pnl_usd: Observed,
    pub yield_usd: Observed,
}

/// The kind's own facts. For `kind` `lp`: `pool`, `geometry` (`bins`,
/// `ticks` or `pool_share`), `has_range` and `reward_token`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PositionDetail {
    pub kind: Option<String>,
    pub pool: Option<String>,
    pub geometry: Option<String>,
    pub has_range: Option<bool>,
    pub reward_token: Option<String>,
}

/// One position of one agent, in the shape every chain and venue fills.
/// `id` is the chain's own id (base58, or a CAIP id on an EVM chain), `None`
/// while nothing is open.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PositionEnvelope {
    pub kind: Option<String>,
    pub venue: Option<String>,
    pub chain: Option<String>,
    pub id: Option<String>,
    pub summary: PositionSummary,
    pub detail: PositionDetail,
}

/// `GET /v1/agents/{id}/positions`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AgentPositions {
    pub agent_id: Option<String>,
    pub kind: Option<String>,
    pub positions: Vec<PositionEnvelope>,
}

/// A chain in the registry.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RegistryChain {
    pub id: Option<String>,
    pub label: Option<String>,
    pub is_evm: Option<bool>,
    pub evm_chain_id: Option<u64>,
    pub native_symbol: Option<String>,
    pub native_decimals: Option<u8>,
    pub explorer: Option<String>,
    pub status: Option<String>,
}

/// One venue in the registry. `capabilities` maps a chain to a capability
/// id to `supported`, `supported_no_ui`, `unsupported`, `inert` or
/// `unknown`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RegistryVenue {
    pub id: Option<String>,
    pub label: Option<String>,
    pub short: Option<String>,
    pub platform: Option<String>,
    pub family: Option<String>,
    pub kind: Option<String>,
    pub chains: Vec<String>,
    pub is_evm: Option<bool>,
    pub gated: Option<bool>,
    pub geometry: Option<serde_json::Value>,
    pub farm: Option<String>,
    pub reward_token: Option<String>,
    pub fees_compound_in_place: Option<bool>,
    pub logo: Option<String>,
    pub docs_slug: Option<String>,
    pub capabilities: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
}

impl RegistryVenue {
    /// The support word for `capability` on `chain`, or `None` when the
    /// venue does not run there.
    pub fn support(&self, chain: &str, capability: &str) -> Option<&str> {
        self.capabilities.get(chain)?.get(capability).map(String::as_str)
    }
}

/// `GET /public/registry`: chains, live kinds, capability ids, the support
/// words and every venue with its support matrix.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Registry {
    pub schema: Option<i64>,
    pub version: Option<String>,
    pub evm_version: Option<String>,
    pub revised: Option<String>,
    pub chains: Vec<RegistryChain>,
    pub kinds: Vec<serde_json::Value>,
    pub capabilities: Vec<serde_json::Value>,
    pub supports: Vec<String>,
    pub venues: Vec<RegistryVenue>,
}

impl Registry {
    /// The venue with this id.
    pub fn venue(&self, id: &str) -> Option<&RegistryVenue> {
        self.venues.iter().find(|v| v.id.as_deref() == Some(id))
    }

    /// True when `venue` supports `capability` on `chain` (`supported` or
    /// `supported_no_ui`).
    pub fn supports_on(&self, venue: &str, chain: &str, capability: &str) -> bool {
        matches!(
            self.venue(venue).and_then(|v| v.support(chain, capability)),
            Some("supported" | "supported_no_ui")
        )
    }
}

/// One bucket of a wallet's value line. `value_usd` is `None` when a
/// position spanning the bucket went unread: a gap, never a partial sum.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WalletHistoryPoint {
    pub t: Option<String>,
    pub value_usd: Option<f64>,
}

/// `GET /public/wallet/{address}/history`: one wallet's LP value over time.
/// `positions` is 0 for a wallet ponk never tracked.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WalletHistory {
    pub range: Option<String>,
    pub bucket_secs: Option<i64>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub points: Vec<WalletHistoryPoint>,
    pub incomplete_buckets: Option<i64>,
    pub positions: Option<i64>,
    pub first_record_at: Option<String>,
}

// --------------------------------------------------------------------------
// Perpetuals on Hyperliquid (0.18.0)
//
// The market and agent routes answer in camelCase; the copilot's fleet plan,
// the fleet body and the closing card in snake_case, as the server writes
// them. Decimal figures the server keeps exactly arrive as strings (read here
// from a string or a number alike), figures computed from live prices as
// numbers. `None` is unknown, never zero.
// --------------------------------------------------------------------------

/// A decimal the server keeps exactly, kept as its string. A number is
/// accepted too and written as it came.
fn de_decimal_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match v {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) => Some(s),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        Some(other) => {
            return Err(serde::de::Error::custom(format!("expected a decimal string, got {other}")))
        }
    })
}

/// One Hyperliquid Perpetuals market.
///
/// `id` is `perp:hyperliquid:<COIN>`. Rates are fractions and positive
/// funding means longs pay shorts; `change24h_pct` is in percent.
/// `leverage_tiers` is `[from_notional_usd, max_leverage]` pairs where
/// leverage falls as size grows, empty when one leverage applies to every
/// size. An agent can run up to `max_leverage`; above 10x the server asks for
/// the high leverage warning to be acknowledged
/// ([`crate::perpetuals::HIGH_LEVERAGE_WARNING`]).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpMarket {
    pub id: Option<String>,
    pub venue: Option<String>,
    pub coin: Option<String>,
    pub symbol: Option<String>,
    pub sz_decimals: Option<i64>,
    pub price_decimals: Option<i64>,
    pub max_leverage: Option<i64>,
    pub leverage_tiers: Vec<(f64, i64)>,
    pub isolated_only: Option<bool>,
    pub mark_px: Option<f64>,
    pub oracle_px: Option<f64>,
    pub mid_px: Option<f64>,
    pub prev_day_px: Option<f64>,
    #[serde(rename = "change24hPct")]
    pub change24h_pct: Option<f64>,
    #[serde(rename = "volume24hUsd")]
    pub volume24h_usd: Option<f64>,
    pub open_interest: Option<f64>,
    pub open_interest_usd: Option<f64>,
    pub funding_rate: Option<f64>,
    pub funding_interval_hours: Option<f64>,
    pub next_funding_time: Option<i64>,
    pub funding_hourly: Option<f64>,
    pub funding_annualized: Option<f64>,
    pub premium: Option<f64>,
    pub trade_url: Option<String>,
}

/// [`Client::perp_markets`](crate::Client::perp_markets): every listed
/// market from one server read of Hyperliquid, refreshed every 5 seconds.
/// `stale` is true when the read served is older than 30 seconds, with
/// `last_error` saying why. Times are ms since the epoch.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpBoard {
    pub venue: Option<String>,
    pub as_of: Option<i64>,
    pub served_at: Option<i64>,
    pub stale: Option<bool>,
    pub last_error: Option<String>,
    pub funding_interval_hours: Option<i64>,
    pub next_funding_time: Option<i64>,
    /// Every listed market, before `q` and `limit`.
    pub total: Option<i64>,
    pub markets: Vec<PerpMarket>,
}

/// [`Client::perp_market`](crate::Client::perp_market): one market from the
/// same snapshot as the board.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpMarketRead {
    pub venue: Option<String>,
    pub as_of: Option<i64>,
    pub served_at: Option<i64>,
    pub stale: Option<bool>,
    pub last_error: Option<String>,
    pub funding_interval_hours: Option<i64>,
    pub next_funding_time: Option<i64>,
    pub market: Option<PerpMarket>,
}

/// One candle: open time `t` (ms), `o h l c`, volume `v` in the coin and the
/// trade count `n`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpCandle {
    pub t: Option<i64>,
    pub o: Option<f64>,
    pub h: Option<f64>,
    pub l: Option<f64>,
    pub c: Option<f64>,
    pub v: Option<f64>,
    pub n: Option<i64>,
}

/// Price candles, oldest first.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpCandles {
    pub id: Option<String>,
    pub coin: Option<String>,
    pub interval: Option<String>,
    pub as_of: Option<i64>,
    pub stale: Option<bool>,
    pub history_limit: Option<i64>,
    pub oldest_available: Option<i64>,
    pub candles: Vec<PerpCandle>,
}

/// One applied hourly funding: `rate` (a fraction), `annualized` and
/// `premium`, at `time` (ms).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpFundingRecord {
    pub time: Option<i64>,
    pub rate: Option<f64>,
    pub annualized: Option<f64>,
    pub premium: Option<f64>,
}

/// Applied hourly funding, oldest first. A positive rate means longs pay
/// shorts.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpFundingHistory {
    pub id: Option<String>,
    pub coin: Option<String>,
    pub days: Option<i64>,
    pub as_of: Option<i64>,
    pub stale: Option<bool>,
    pub funding_interval_hours: Option<i64>,
    pub next_funding_time: Option<i64>,
    pub current_rate: Option<f64>,
    pub records: Vec<PerpFundingRecord>,
}

/// One open position on Hyperliquid, as a 0x wallet holds it. `size` is in
/// contracts. `liquidation_px` is `None` where Hyperliquid gives none.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpPosition {
    pub market: Option<String>,
    pub coin: Option<String>,
    pub side: Option<String>,
    pub size: Option<f64>,
    pub entry_px: Option<f64>,
    pub mark_px: Option<f64>,
    pub position_value: Option<f64>,
    pub unrealized_pnl: Option<f64>,
    pub return_on_equity: Option<f64>,
    pub liquidation_px: Option<f64>,
    pub margin_used: Option<f64>,
    pub margin_mode: Option<String>,
    pub leverage: Option<i64>,
    pub cum_funding_since_open: Option<f64>,
}

/// A 0x wallet's Hyperliquid account (`accountValue`, `totalNotional`,
/// `marginUsed`, `withdrawable`, each `None` when not given) and its open
/// positions, largest first.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpWallet {
    pub address: Option<String>,
    pub account: Option<serde_json::Value>,
    pub positions: Vec<PerpPosition>,
    pub as_of_ms: Option<i64>,
    pub stale: Option<bool>,
}

/// One market of a wallet's 30 days, or (as `summary`) the total. On the
/// total, `windows` is the net realized over `d1`, `d7` and `d30`, each
/// `None` when the fills read did not reach that far.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpPnlLine {
    pub market: Option<String>,
    pub coin: Option<String>,
    pub realized_pnl: Option<f64>,
    pub fees: Option<f64>,
    pub net: Option<f64>,
    pub volume_usd: Option<f64>,
    pub fills: Option<i64>,
    pub closes: Option<i64>,
    pub liquidations: Option<i64>,
    pub unrealized_pnl: Option<f64>,
    pub windows: Option<serde_json::Value>,
    pub covered_from_ms: Option<i64>,
    pub full_window: Option<bool>,
}

/// A 0x wallet's Perpetuals PnL over 30 days from its own fills. Funding is
/// NOT in these figures (`excludes`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpWalletPnl {
    pub address: Option<String>,
    pub markets: Vec<PerpPnlLine>,
    pub summary: Option<PerpPnlLine>,
    pub excludes: Vec<String>,
    pub window_days: Option<i64>,
    pub fills_read: Option<i64>,
    pub read_at: Option<String>,
}

/// One wallet's open position on the curated book.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpBookRow {
    /// `address`, `label`, `emoji`, `color`, `source`, `agentSlug`.
    pub wallet: Option<serde_json::Value>,
    pub position: Option<PerpPosition>,
    pub as_of: Option<String>,
}

/// Who is long and who is short on one market. `long_usd` is `None` when
/// nobody is long, `short_usd` when nobody is short.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpBookMarket {
    pub market: Option<String>,
    pub coin: Option<String>,
    pub longs: Option<i64>,
    pub shorts: Option<i64>,
    pub long_usd: Option<f64>,
    pub short_usd: Option<f64>,
}

/// The curated wallets' open Perpetuals positions as each wallet's last read
/// stored them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpBook {
    pub scope: Option<String>,
    pub market: Option<String>,
    pub rows: Vec<PerpBookRow>,
    pub markets: Vec<PerpBookMarket>,
    pub wallets_in_scope: Option<i64>,
    pub wallets_read: Option<i64>,
    pub read_at: Option<String>,
}

/// What the one Perpetuals sentence parser read. `ok` true carries `parsed`
/// (`intent` `open`, `close` or `tighten_stop`); `ok` false carries
/// `sentence`, asking for what is missing.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpParse {
    pub ok: Option<bool>,
    pub parsed: Option<serde_json::Value>,
    pub sentence: Option<String>,
}

/// The ticket's figures from live prices.
///
/// `needs_confirmation` is true above 10x or with the stop-room warning,
/// where create needs the agent's name typed as
/// [`crate::perpetuals::PerpTrade::confirmation_text`]. `stop_room_warning`
/// is set when the stop is inside the liquidation price but liquidation is
/// closer than twice the stop's distance; `atr_warning` when the stop sits
/// inside the market's usual move. Each is `None` otherwise, and from an
/// older server.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpTicket {
    pub sentence: Option<String>,
    pub side: Option<String>,
    pub coin: Option<String>,
    pub leverage: Option<i64>,
    pub margin_usd: Option<f64>,
    pub notional_usd: Option<f64>,
    /// Coins.
    pub size: Option<f64>,
    pub liquidation_price: Option<f64>,
    /// The adverse move to liquidation, a fraction.
    pub liquidation_move: Option<f64>,
    pub stop_price: Option<f64>,
    pub stop_fraction: Option<f64>,
    pub stop_defaulted: Option<bool>,
    pub loss_at_stop_usd: Option<f64>,
    pub take_profit_price: Option<f64>,
    pub high_leverage: Option<bool>,
    pub needs_confirmation: Option<bool>,
    pub stop_room_warning: Option<String>,
    pub atr_warning: Option<String>,
}

/// The rates the agent's authorization will state, in basis points. Sent on
/// the confirm step only; `None` in practice.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpFeeRates {
    pub activation_bps: Option<i64>,
    pub performance_bps: Option<i64>,
    pub exit_bps: Option<i64>,
}

/// Every create gate on live prices, creating nothing. `ok` true carries
/// `ticket`, `fees` and `warnings`, what the confirm step warns about, never a
/// refusal (a crowded side, a thin market, unknown funding or volume, above
/// 10x, a stop with little room before liquidation). `needs_confirmation` is
/// true above 10x OR with the stop-room warning, where create needs
/// [`crate::perpetuals::PerpTrade::confirmation_text`] typed by the user
/// (above 10x the gap sentence, otherwise the agent's name);
/// `confirmation_warnings` is the warnings it acknowledges, a part of
/// `warnings`. `break_even`, `trail` and `trail_fraction` are the stop
/// management the agent would run; `break_even_at_px` and
/// `trail_starts_at_px` are where each step would first move the stop,
/// `None` for a step that is off. Only the server knows the stop-room warning, so this
/// preview is the authority ([`crate::perpetuals::needs_confirmation`] takes
/// it). `ok` false carries `sentence` (a stop at or past the liquidation
/// price is refused, naming a stop that would work). An older server sends
/// neither list: each is empty.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpPreview {
    pub ok: Option<bool>,
    pub sentence: Option<String>,
    pub network: Option<String>,
    pub practice: Option<bool>,
    pub name: Option<String>,
    pub ticket: Option<PerpTicket>,
    pub fees: Option<PerpFeeRates>,
    pub needs_confirmation: Option<bool>,
    pub warnings: Vec<String>,
    pub confirmation_warnings: Vec<String>,
    pub break_even: Option<bool>,
    pub trail: Option<bool>,
    pub trail_fraction: Option<f64>,
    pub break_even_at_px: Option<f64>,
    pub trail_starts_at_px: Option<f64>,
    /// The custom rule set as the server normalised it, when one was sent,
    /// and what it warns about.
    pub rules: Option<serde_json::Value>,
    pub rule_warnings: Vec<String>,
}

/// The new agent and its ticket; or, from
/// [`Client::perp_say`](crate::Client::perp_say), a close or a stop
/// tightening recorded (`agent_id`, `request`, `sentence`).
///
/// `ticket` is the ticket's sentence and `ticket_figures` its numbers (with
/// `needs_confirmation`, `stop_room_warning` and `atr_warning`).
/// `next` says what happens next: a live agent waits for its owner to
/// authorize it in the app and fund its Hyperliquid account. `warnings` is
/// what the agent opens with a warning about, as the preview said (empty from
/// an older server).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpCreated {
    pub id: Option<String>,
    pub network: Option<String>,
    pub practice: Option<bool>,
    pub ticket: Option<String>,
    pub liquidation_price: Option<f64>,
    pub stop_price: Option<f64>,
    pub ticket_figures: Option<PerpTicket>,
    pub fees: Option<PerpFeeRates>,
    pub warnings: Vec<String>,
    /// What the custom rule set warns about (empty without rules).
    pub rule_warnings: Vec<String>,
    pub next: Option<String>,
    pub agent_id: Option<String>,
    pub request: Option<String>,
    pub sentence: Option<String>,
}

impl PerpCreated {
    /// True when an agent was created (a say that was a close or a stop
    /// tightening created none).
    pub fn created(&self) -> bool {
        self.id.is_some()
    }
}

/// [`Client::perp_acknowledge`](crate::Client::perp_acknowledge).
/// `needs_confirmation` true (`ok` false): nothing changed; show the user
/// every line of `confirmation_warnings`, have them type what is asked (with
/// `high_leverage` the gap sentence, otherwise `name`), and call again with
/// what they typed. `ok` true: nothing needed acknowledging, or what was
/// typed matched and `acknowledged_warnings` were recorded; the
/// agent opens on its next check with the stop the user chose.
/// `acknowledged` is the kinds acknowledged (`high_leverage`, `stop_room`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpAcknowledged {
    pub ok: Option<bool>,
    pub needs_confirmation: Option<bool>,
    pub high_leverage: Option<bool>,
    pub name: Option<String>,
    pub confirmation_warnings: Vec<String>,
    pub acknowledged: Vec<String>,
    pub acknowledged_warnings: Vec<String>,
    pub sentence: Option<String>,
}

/// A close or a stop tightening recorded: `request` is `close` or
/// `tighten_stop`, carried out by the agent on its next ticks.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpOwnerAnswer {
    pub agent_id: Option<String>,
    pub request: Option<String>,
    pub sentence: Option<String>,
}

/// The newest decision on a list row.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpDecisionCode {
    pub code: Option<String>,
    pub at: Option<String>,
}

/// One row of [`Client::perp_agents`](crate::Client::perp_agents).
/// `realized_net_usd` is after Hyperliquid's trading fees and funding, `None`
/// before anything was booked; `booking_pending` is true while a close is
/// not booked yet.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpAgentRow {
    pub id: Option<String>,
    pub name: Option<String>,
    pub status: Option<String>,
    pub created_at: Option<String>,
    pub network: Option<String>,
    pub coin: Option<String>,
    pub direction: Option<String>,
    pub leverage: Option<i64>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub capital_usd: Option<String>,
    pub practice: Option<bool>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub realized_net_usd: Option<String>,
    pub decision: Option<PerpDecisionCode>,
    pub exiting: Option<bool>,
    pub booking_pending: Option<bool>,
}

/// The agent account's balances, decimal strings.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpBalances {
    #[serde(deserialize_with = "de_decimal_string")]
    pub perps_value_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub withdrawable_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub spot_usdc: Option<String>,
    pub account_mode: Option<String>,
}

/// The agent's open position. `margin_usage` is maintenance margin over
/// equity (1 is liquidation); `stop_price` is the reduce-only stop resting on
/// Hyperliquid.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpPositionNow {
    pub side: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub size: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub entry_price: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub mark_price: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub notional_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub unrealized_pnl_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub margin_usd: Option<String>,
    pub margin_usage: Option<f64>,
    pub liquidation_price: Option<f64>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub stop_price: Option<String>,
}

/// The agent's Hyperliquid account, from its last tick (stale after 150
/// seconds), else one read. `unavailable` set means the account is not read
/// and says why; `value_unavailable` set means the balances are not this
/// read's.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpAccount {
    pub unavailable: Option<String>,
    pub network: Option<String>,
    pub practice: Option<bool>,
    pub coin: Option<String>,
    pub read_at_ms: Option<i64>,
    pub age_ms: Option<i64>,
    pub stale: Option<bool>,
    pub booking_pending: Option<bool>,
    pub value_unavailable: Option<String>,
    pub balances: Option<PerpBalances>,
    pub position: Option<PerpPositionNow>,
}

/// The trade.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpAgentConfig {
    pub network: Option<String>,
    pub coin: Option<String>,
    pub direction: Option<String>,
    pub leverage: Option<i64>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub capital_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub stop_loss_pct: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub take_profit_pct: Option<String>,
    pub practice: Option<bool>,
    /// What the agent was warned about when it was created (empty for an
    /// older agent).
    pub warnings: Vec<String>,
    /// The warnings the typed name acknowledged, by kind (`high_leverage`,
    /// `stop_room`): at create only those that ticket raised, and any
    /// acknowledged later with
    /// [`Client::perp_acknowledge`](crate::Client::perp_acknowledge). Empty
    /// from an older server.
    pub acknowledged: Vec<String>,
    /// Break-even and the trail as the agent runs them; an older agent reads
    /// as the defaults.
    pub break_even: Option<bool>,
    pub trail: Option<bool>,
    pub trail_fraction: Option<f64>,
    /// The custom rule set the agent runs (`None` without rules). Rules are
    /// switched off for accounts until Ponk turns them on.
    pub rules: Option<serde_json::Value>,
}

/// The limits in force for funding the agent from a Solana wallet, in
/// dollars. Present only where it is switched on, for a live mainnet agent.
/// The deposit is signed by the owner's own Solana wallet: an API key never
/// reaches those routes, a wallet session does
/// ([`Client::perp_sol_fund_prepare`](crate::Client::perp_sol_fund_prepare)).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpSolFunding {
    pub max_usd: Option<i64>,
    pub daily_max_usd: Option<i64>,
}

/// One decision: its reason `codes` and `sentences`, and `sent`, the
/// Hyperliquid action types sent that tick. A day of holding is one row.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpDecision {
    pub codes: Vec<String>,
    pub sentences: Vec<String>,
    pub sent: Vec<String>,
    pub practice: Option<bool>,
    pub at: Option<String>,
}

/// Realized net against the high-water mark, after Hyperliquid's trading
/// fees and funding.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpRealized {
    #[serde(deserialize_with = "de_decimal_string")]
    pub net_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub high_water_usd: Option<String>,
}

/// An exit in progress.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpExitState {
    pub status: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub amount_usd: Option<String>,
}

/// The agent as it stands. `agent_account` is its own Hyperliquid address,
/// `None` until it is authorized. `sol_funding` is set when it can be funded
/// from a Solana wallet. Deleting is
/// [`Client::delete_agent`](crate::Client::delete_agent): refused (409) while
/// its Hyperliquid account holds a position or $0.01 or more, a withdrawal is
/// on its way, or the account cannot be read; a practice agent, or one never
/// authorized, always deletes.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpAgent {
    pub id: Option<String>,
    pub status: Option<String>,
    pub agent_account: Option<String>,
    pub account: Option<PerpAccount>,
    pub exit_fee_bps: Option<i64>,
    pub config: Option<PerpAgentConfig>,
    pub decision: Option<PerpDecision>,
    pub realized: Option<PerpRealized>,
    pub exit: Option<PerpExitState>,
    pub sol_funding: Option<PerpSolFunding>,
}

/// One order the agent sent, with its `purpose` and `status`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpOrder {
    pub purpose: Option<String>,
    pub side: Option<String>,
    #[serde(rename = "type")]
    pub order_type: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub size: Option<String>,
    pub reduce_only: Option<bool>,
    pub status: Option<String>,
    pub sentence: Option<String>,
    pub at: Option<String>,
}

/// One fill: Hyperliquid's `closed_pnl` and trading `fee`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpFill {
    pub coin: Option<String>,
    pub side: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub px: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub sz: Option<String>,
    pub dir: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub closed_pnl: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub fee: Option<String>,
    pub liquidation: Option<bool>,
    pub time_ms: Option<i64>,
}

/// One hourly funding payment. `usdc` is signed: negative was paid.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpFundingPayment {
    pub coin: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub usdc: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub funding_rate: Option<String>,
    pub time_ms: Option<i64>,
}

/// One Ponk fee transfer: `kind` (`activation`, `performance`, `exit`) and
/// `recipient` (`treasury`, `referrer`). A fee Hyperliquid would refuse is
/// never sent: it stays `pending` until it can go, and it never holds up the
/// owner's withdrawal or the agent's entry.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpFeeLeg {
    pub kind: Option<String>,
    pub recipient: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub amount_usd: Option<String>,
    pub status: Option<String>,
    pub at: Option<String>,
}

/// One withdrawal to the address proven in the agent's authorization.
/// `solana_payout` is set when it was paid to the owner's Solana wallet.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpWithdrawal {
    pub status: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub amount_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub exit_fee_usd: Option<String>,
    pub destination: Option<String>,
    pub sentence: Option<String>,
    pub at: Option<String>,
    pub solana_payout: Option<PerpSolPayout>,
}

/// Everything the agent did on Hyperliquid, newest first.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpLedger {
    pub orders: Vec<PerpOrder>,
    pub fills: Vec<PerpFill>,
    pub funding: Vec<PerpFundingPayment>,
    pub fees: Vec<PerpFeeLeg>,
    pub withdrawals: Vec<PerpWithdrawal>,
}

/// The closing card, computed on the server. `pnl_usd` is the realized net
/// after every fee; `None` with `pnl_unavailable` while a transfer is
/// settling or the latest fills are not booked. `pnl_pct` is percent of
/// `capital_usd`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpExitCard {
    pub kind: Option<String>,
    pub agent_id: Option<String>,
    pub venue: Option<String>,
    pub venue_name: Option<String>,
    pub market: Option<String>,
    pub coin: Option<String>,
    pub side: Option<String>,
    pub leverage: Option<i64>,
    pub high_leverage: Option<bool>,
    pub practice: Option<bool>,
    pub network: Option<String>,
    pub pnl_usd: Option<f64>,
    pub pnl_pct: Option<f64>,
    pub pnl_unavailable: Option<String>,
    pub note: Option<String>,
    pub capital_usd: Option<f64>,
    pub referral_code: Option<String>,
    pub opened_at: Option<String>,
    pub closed_at: Option<String>,
    pub duration_secs: Option<i64>,
    pub position_open: Option<bool>,
    pub realized: Option<bool>,
    pub liquidated: Option<bool>,
}

/// The exit requested. `destination` is the withdrawal address proven in
/// the agent's authorization, or the owner's Solana wallet when the
/// authorization names a Solana payout (`solana_payout`, paid as USDC through
/// Circle).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpExit {
    pub status: Option<String>,
    pub destination: Option<String>,
    pub solana_payout: Option<PerpSolanaPayout>,
    pub exit_fee_bps: Option<i64>,
    pub sentence: Option<String>,
}

/// The owner's Solana wallet and its USDC account an exit pays.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpSolanaPayout {
    pub wallet: Option<String>,
    pub usdc_account: Option<String>,
}

/// One order book level: price, size in the coin, number of orders.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpBookLevel {
    pub px: Option<f64>,
    pub sz: Option<f64>,
    pub n: Option<i64>,
}

/// One market's order book now, bids and asks best first. `mid` and
/// `spread` are `None` while a side is empty; `as_of` is the venue's book
/// time in milliseconds.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpOrderBook {
    pub market: Option<String>,
    pub coin: Option<String>,
    pub as_of: Option<i64>,
    pub bids: Vec<PerpBookLevel>,
    pub asks: Vec<PerpBookLevel>,
    pub mid: Option<f64>,
    pub spread: Option<f64>,
}

/// A public trade's identity: the board's name (anonymous unless the owner
/// shows one) and the profile key it links. Never an id.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpResultIdentity {
    pub name: Option<String>,
    pub slug: Option<String>,
}

/// One public trade by a live Perpetuals agent. While `status` is `open`,
/// `exit_px`, `realized_usd` and `roe_pct` are `None`, never 0.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpResult {
    pub identity: Option<PerpResultIdentity>,
    pub coin: Option<String>,
    pub side: Option<String>,
    pub leverage: Option<i64>,
    pub status: Option<String>,
    pub opened_at: Option<String>,
    pub closed_at: Option<String>,
    pub entry_px: Option<f64>,
    pub exit_px: Option<f64>,
    pub realized_usd: Option<f64>,
    pub roe_pct: Option<f64>,
    pub margin_usd: Option<f64>,
}

/// Closed trades, how many made money, and what they made together (`None`
/// when nothing closed).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpResultsSummary {
    pub closed: Option<i64>,
    pub won: Option<i64>,
    pub realized_usd: Option<f64>,
}

/// Ponk's live Perpetuals agents' real trades, newest first. Practice agents
/// and agents hidden from the board are never listed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpResults {
    pub as_of: Option<i64>,
    pub market: Option<String>,
    pub rows: Vec<PerpResult>,
    pub summary: Option<PerpResultsSummary>,
}

/// One leg of a Perpetuals plan. `needs_confirmation` is true above 10x OR
/// with the stop-room warning: the leg starts only with its agent's name
/// typed by the user, after `confirmation_warnings` was shown. A leg with
/// `refusal` is not planned; the rest still start.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpPlanLeg {
    pub index: Option<i64>,
    pub name: Option<String>,
    pub coin: Option<String>,
    pub direction: Option<String>,
    pub leverage: Option<i64>,
    pub leverage_defaulted: Option<bool>,
    pub capital_usd: Option<String>,
    pub stop_pct: Option<f64>,
    pub stop_defaulted: Option<bool>,
    pub take_profit_pct: Option<f64>,
    pub ticket: Option<PerpTicket>,
    pub high_leverage: Option<bool>,
    pub needs_confirmation: Option<bool>,
    pub confirmation_warnings: Vec<String>,
    pub note: Option<String>,
    pub refusal: Option<String>,
}

/// The legs that will start: count, capital, notional and what every stop
/// together loses, before fees and slippage.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpPlanTotals {
    pub agents: Option<i64>,
    pub capital_usd: Option<String>,
    pub notional_usd: Option<f64>,
    pub loss_at_stops_usd: Option<f64>,
}

/// A fleet of Perpetuals agents planned from one sentence. `state` is
/// `ready`, `refused` or `started`; after a start, `fleet_id`, `agents` and
/// `sign_url`, the fleet page where each agent is authorized and funded.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpFleetPlan {
    pub id: Option<String>,
    pub kind: Option<String>,
    pub state: Option<String>,
    pub text: Option<String>,
    pub echo: Option<String>,
    pub refusal: Option<serde_json::Value>,
    pub network: Option<String>,
    pub practice: Option<bool>,
    pub legs: Vec<PerpPlanLeg>,
    pub totals: Option<PerpPlanTotals>,
    pub fleet_stop_pct: Option<f64>,
    pub fees: Option<serde_json::Value>,
    /// `app` or `api`: who `fees` was priced for.
    pub fees_for: Option<String>,
    pub signatures: Option<String>,
    pub notes: Vec<String>,
    pub can_start: Option<bool>,
    pub fleet_id: Option<String>,
    pub agents: Vec<serde_json::Value>,
    pub sign_url: Option<String>,
}

/// A fleet agent's open position.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpFleetPosition {
    pub side: Option<String>,
    pub size: Option<String>,
    pub entry_price: Option<String>,
    pub mark_price: Option<String>,
    pub notional_usd: Option<f64>,
    pub margin_usd: Option<f64>,
    pub unrealized_pnl_usd: Option<f64>,
    pub margin_usage: Option<f64>,
    pub liquidation_price: Option<f64>,
    /// How far the mark is from the estimated liquidation, percent.
    pub liquidation_distance_pct: Option<f64>,
    pub stop_price: Option<String>,
}

/// One Perpetuals agent of a fleet. `pnl_usd` is `None` with `pnl_reason`
/// when it cannot be read. `needs` is `authorize`, `fund` or `nothing`;
/// `close` is `{state, sentence}`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpFleetRow {
    pub agent_id: Option<String>,
    pub name: Option<String>,
    pub status: Option<String>,
    pub coin: Option<String>,
    pub direction: Option<String>,
    pub leverage: Option<i64>,
    pub capital_usd: Option<String>,
    pub stop_pct: Option<String>,
    pub take_profit_pct: Option<String>,
    pub practice: Option<bool>,
    pub network: Option<String>,
    pub high_leverage: Option<bool>,
    pub account_unavailable: Option<String>,
    pub read_at_ms: Option<i64>,
    pub stale: Option<bool>,
    pub funding_in_flight: Option<bool>,
    pub value_usd: Option<f64>,
    pub realized_net_usd: Option<f64>,
    pub ponk_fees_usd: Option<f64>,
    pub ponk_fees_pending_usd: Option<f64>,
    pub has_account: Option<bool>,
    pub under_withdrawal_fee: Option<bool>,
    pub unrealized_pnl_usd: Option<f64>,
    pub pnl_usd: Option<f64>,
    pub pnl_reason: Option<String>,
    pub booking_pending: Option<bool>,
    pub position: Option<PerpFleetPosition>,
    pub mandate: Option<String>,
    pub funded: Option<bool>,
    pub needs: Option<String>,
    pub close: Option<serde_json::Value>,
    pub decision: Option<serde_json::Value>,
}

/// The fleet's totals. A total over part of the fleet is never shown: the
/// figure is `None` and `reason` says why.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpFleetTotals {
    pub value_usd: Option<f64>,
    pub pnl_usd: Option<f64>,
    pub realized_net_usd: Option<f64>,
    pub unrealized_pnl_usd: Option<f64>,
    pub notional_usd: Option<f64>,
    pub margin_usd: Option<f64>,
    pub margin_usage: Option<f64>,
    pub max_margin_usage: Option<f64>,
    pub max_margin_usage_agent: Option<String>,
    pub nearest_liquidation_pct: Option<f64>,
    pub nearest_liquidation_agent: Option<String>,
    pub open_positions: Option<i64>,
    pub reason: Option<String>,
}

/// What the fleet still needs from its owner.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpFleetFunding {
    pub to_authorize: Option<i64>,
    pub to_fund: Option<i64>,
    pub sign_url: Option<String>,
    pub sentence: Option<String>,
}

/// [`CopilotFleet::perp`]: every Perpetuals agent of the fleet and the totals.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpFleet {
    pub network: Option<String>,
    pub practice: Option<bool>,
    pub rows: Vec<PerpFleetRow>,
    pub totals: Option<PerpFleetTotals>,
    pub funding: Option<PerpFleetFunding>,
    pub exit_fee_bps: Option<i64>,
}

/// What one agent said when the fleet moved every agent's own stop.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PerpStopAnswer {
    pub agent_id: Option<String>,
    pub name: Option<String>,
    pub ok: Option<bool>,
    pub sentence: Option<String>,
}

/// [`Client::copilot_tighten_agent_stops`](crate::Client::copilot_tighten_agent_stops):
/// the fleet, and what each agent said.
///
/// The server sends the list under `answers`, and `agents` stays the fleet's
/// agent count. An older server sent it under `agents`, the key that also
/// carries the count (the list, written last, is the one a JSON reader keeps).
/// Either is read, `answers` first.
#[derive(Debug, Clone, Default)]
pub struct PerpFleetStop {
    pub fleet: CopilotFleetSummary,
    pub answers: Vec<PerpStopAnswer>,
}

impl PerpFleetStop {
    /// Read the answer from its decoded JSON.
    pub fn from_value(mut value: serde_json::Value) -> Result<Self, serde_json::Error> {
        let decode = |items: Vec<serde_json::Value>| {
            items.into_iter().map(serde_json::from_value).collect::<Result<Vec<PerpStopAnswer>, _>>()
        };
        let Some(m) = value.as_object_mut() else {
            return Ok(Self { fleet: serde_json::from_value(value)?, answers: Vec::new() });
        };
        let newer = match m.remove("answers") {
            Some(serde_json::Value::Array(items)) => Some(items),
            _ => None,
        };
        let older = match m.remove("agents") {
            Some(serde_json::Value::Array(items)) => Some(items),
            Some(count) => {
                m.insert("agents".into(), count);
                None
            }
            None => None,
        };
        let answers = match (newer, older) {
            (Some(items), _) | (None, Some(items)) => decode(items)?,
            (None, None) => Vec::new(),
        };
        Ok(Self { fleet: serde_json::from_value(value)?, answers })
    }
}


// --------------------------------------------------------------------------
// 0.21.0
// --------------------------------------------------------------------------

/// What an exit or a withdrawal of this agent is charged, shown before the
/// owner confirms ([`Client::exit_fee`](crate::Client::exit_fee)).
///
/// `applies` is whether a withdrawal made now pays the exit fee; `fee_bps`
/// the rate in basis points of what is withdrawn (0 when the fee is switched
/// off). `ponk_tier` is the owner's $PONK holder tier (`none`, `1m` at 10%
/// off, `5m` at 20% off) and `holds_ponk` whether it is any tier. An agent
/// that never opened a position (`deployed` false) pays nothing, and an
/// approval signed before the fee existed (`mandate_covers` false) pays
/// nothing until it is renewed. `statement` is the sentence for a confirm
/// dialog.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ExitFeeQuote {
    pub applies: Option<bool>,
    pub fee_bps: Option<u16>,
    pub holds_ponk: Option<bool>,
    pub ponk_tier: Option<String>,
    pub deployed: Option<bool>,
    pub mandate_covers: Option<bool>,
    pub statement: Option<String>,
}

/// The closing card of a position the owner closed from their own wallet,
/// keyed by the close transaction
/// ([`Client::position_close_card`](crate::Client::position_close_card)).
///
/// `pnl_usd` is the realized P&L stored when the close was reported (the
/// value at the last read before signing, less the cost basis),
/// `capital_usd` what it is measured on and `pnl_pct` the percent of it.
/// `fees_usd` and `il_usd` are not separable per position and stay `None`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PositionCloseCard {
    pub signature: Option<String>,
    pub dex: Option<String>,
    pub position_address: Option<String>,
    pub pool_address: Option<String>,
    pub pnl_usd: Option<f64>,
    pub pnl_pct: Option<f64>,
    pub capital_usd: Option<f64>,
    pub value_usd: Option<f64>,
    pub fees_usd: Option<f64>,
    pub il_usd: Option<f64>,
    pub closed_at: Option<String>,
}

/// One UNSIGNED Solana transaction that deposits SOL or USDC into a
/// Perpetuals agent's own Hyperliquid account as USDC, through Relay,
/// simulated against live state before it is returned
/// ([`Client::perp_sol_fund_prepare`](crate::Client::perp_sol_fund_prepare)).
///
/// `transaction` is base64 for the owner's Solana wallet to sign (sign only,
/// do not send: [`Client::perp_sol_fund_submit`](crate::Client::perp_sol_fund_submit)
/// sends it once). `amount_usd` is what is paid in, `arrives_usd` what Relay
/// quoted to arrive and `at_least_usd` its slippage floor, `relay_fee_usd`
/// Relay's own fee, `network_fee_sol` the Solana fee. A refund goes back to
/// `refund_to`. The prepared deposit expires at `expires_at`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpSolFundingQuote {
    pub funding_id: Option<String>,
    pub transaction: Option<String>,
    pub asset: Option<String>,
    pub amount: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub amount_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub arrives_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub at_least_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub relay_fee_usd: Option<String>,
    pub time_estimate_secs: Option<u64>,
    pub route: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub network_fee_sol: Option<String>,
    pub refund_to: Option<String>,
    pub relay_request_id: Option<String>,
    pub slippage_bps: Option<u32>,
    pub agent_account: Option<String>,
    pub expires_at: Option<String>,
    pub simulated: Option<bool>,
}

/// A deposit sent: `status` is `submitted`, or `unknown` when the send
/// answered with an error and the chain decides. Never sent twice: read
/// [`Client::perp_sol_fundings`](crate::Client::perp_sol_fundings) rather
/// than submit again.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpSolFundingSent {
    pub funding_id: Option<String>,
    pub status: Option<String>,
    pub signature: Option<String>,
    pub sentence: Option<String>,
}

/// One deposit from a Solana wallet, newest first. `status` is `prepared`,
/// `submitted`, `landed`, `delivered`, `refunded` (Relay refunds to the same
/// Solana wallet), `failed`, `expired`, `unknown` or `relay_unknown`;
/// `outcome_unknown` is true for the last two, while the chain or Relay has
/// not said which. `links` holds where each leg can be checked (`solana`,
/// `relay`, `delivery`, `refund`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpSolDeposit {
    pub id: Option<String>,
    pub asset: Option<String>,
    pub amount: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub arrives_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub at_least_usd: Option<String>,
    pub status: Option<String>,
    pub sentence: Option<String>,
    pub signature: Option<String>,
    pub relay_request_id: Option<String>,
    pub destination_tx: Option<String>,
    pub wallet: Option<String>,
    pub outcome_unknown: Option<bool>,
    pub links: Option<serde_json::Value>,
    pub created_at: Option<String>,
}

/// A withdrawal paid as USDC to the owner's Solana wallet through Circle.
///
/// `status` is `sent`, `burned`, `attested` or `delivered` (once the USDC is
/// minted into `usdc_account`, read from the Solana side), `amount_usd` what
/// left Hyperliquid and `minted_usd` what arrived (`None` until it did),
/// `burn_tx` and `mint_tx` the two legs. `outcome_unknown` is true while a
/// payout is overdue and not delivered: read it again rather than retry,
/// nothing is ever sent twice.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpSolPayout {
    pub withdrawal_id: Option<String>,
    pub wallet: Option<String>,
    pub usdc_account: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub amount_usd: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub minted_usd: Option<String>,
    pub status: Option<String>,
    pub outcome_unknown: Option<bool>,
    pub burn_tx: Option<String>,
    pub mint_tx: Option<String>,
    pub sentence: Option<String>,
    pub created_at: Option<String>,
}

/// A Perpetuals agent's custom rule set (`None` without rules), whether
/// rules can be set on it (`enabled`: false while rules are switched off,
/// or on a hedge), its `direction` and its largest position
/// (`max_position_usd`, capital times leverage), which an `open` or `add`
/// rule's `size_usd` may not pass.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PerpRules {
    pub enabled: Option<bool>,
    pub rules: Option<serde_json::Value>,
    pub direction: Option<String>,
    pub max_position_usd: Option<f64>,
}

/// A rule set saved (`rules` as normalised, `None` when removed) and what it
/// warns about.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RulesSaved {
    pub ok: Option<bool>,
    pub rules: Option<serde_json::Value>,
    pub warnings: Vec<String>,
}

/// A rule set checked exactly as create and update check it, creating
/// nothing. A refused set is an `Err` naming the field.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RulesCheck {
    pub ok: Option<bool>,
    pub config: Option<serde_json::Value>,
    pub warnings: Vec<String>,
}

/// One link an order rule prepared: the `/orders/sign` page that signs
/// exactly the orders the rule named, in the owner's own wallet, until
/// `expires_at`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OrderRuleLink {
    pub id: Option<String>,
    pub fired_at: Option<String>,
    pub expires_at: Option<String>,
    pub sign_url: Option<String>,
    pub reason: Option<String>,
}

/// One Jupiter order rule. When its condition holds the server PREPARES the
/// orders and notifies the owner with a link to sign them; it never places
/// an order itself. `status` is `active`, `paused` or `done`; `armed` is
/// whether the condition was false at some read since the last fire.
/// `links` are its last 5 prepared links.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OrderRule {
    pub id: Option<String>,
    pub name: Option<String>,
    pub wallet: Option<String>,
    pub status: Option<String>,
    pub config: Option<serde_json::Value>,
    pub fires: Option<i64>,
    pub armed: Option<bool>,
    pub last_fired_at: Option<String>,
    pub last_checked_at: Option<String>,
    pub last_reason: Option<String>,
    pub created_at: Option<String>,
    pub links: Vec<OrderRuleLink>,
}

/// The account's order rules.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct OrderRules {
    pub enabled: Option<bool>,
    pub rules: Vec<OrderRule>,
}

/// What a hedge on a pool or LP agent would open now, creating nothing.
///
/// `eligible` false carries `why`. Otherwise `coin` is the Hyperliquid
/// market and `token` the volatile token it shorts, `hedge_size` the short in
/// the market's units and `hedge_usd` its notional at `mark_px`,
/// `margin_needed_usd` and `capital_usd` what the hedge account needs,
/// `below_minimum` whether the short is under Hyperliquid's smallest order.
/// `basis` says what the size was read from (`position`, `deposit` or
/// `none`). `funding_hourly` is Hyperliquid's hourly rate, never an APR;
/// `funding_for_short` is `cost`, `income` or `none`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HedgePreview {
    pub eligible: Option<bool>,
    pub why: Option<String>,
    pub coin: Option<String>,
    pub token: Option<String>,
    pub mark_px: Option<f64>,
    pub funding_hourly: Option<f64>,
    pub funding_for_short: Option<String>,
    pub basis: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub hedge_size: Option<String>,
    pub hedge_usd: Option<f64>,
    pub margin_needed_usd: Option<f64>,
    pub capital_usd: Option<f64>,
    pub below_minimum: Option<bool>,
}

/// The link between an LP agent and the Perpetuals agent that hedges it.
/// `ratio`, `band_pct` and `min_change_usd` are decimal strings.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HedgeLink {
    pub lp_agent_id: Option<String>,
    pub perp_agent_id: Option<String>,
    pub coin: Option<String>,
    pub volatile_token: Option<String>,
    pub coin_unit: Option<i64>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub ratio: Option<String>,
    pub leverage: Option<i64>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub band_pct: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub min_change_usd: Option<String>,
    pub cooldown_secs: Option<i64>,
    pub practice: Option<bool>,
    pub enabled: Option<bool>,
}

/// A hedge set or switched off: the link, whether this call made the
/// hedge's Perpetuals agent (`created`), what its account is funded with
/// (`capital_usd`), `next` or `sentence`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HedgeSet {
    pub hedge: Option<HedgeLink>,
    pub created: Option<bool>,
    pub capital_usd: Option<f64>,
    pub next: Option<String>,
    pub sentence: Option<String>,
}

/// The hedge as it stands. `exposure` is the volatile tokens the LP position
/// holds (`volatileTokens`, `lpOpen`, `readAt`, `why`), `target_size` the
/// short the hedge aims for, `hedge_size` the short it holds,
/// `net_exposure_tokens` and `net_exposure_usd` what is left unhedged,
/// `result` the hedge's own P&L (`hedgePnlUsd`) and funding (`fundingUsd`).
/// `account` is the hedge agent's Hyperliquid account; `decision` its newest
/// decision.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Hedge {
    pub hedge: Option<HedgeLink>,
    pub exposure: Option<serde_json::Value>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub target_size: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub hedge_size: Option<String>,
    #[serde(deserialize_with = "de_decimal_string")]
    pub net_exposure_tokens: Option<String>,
    pub net_exposure_usd: Option<f64>,
    pub result: Option<serde_json::Value>,
    pub perp_status: Option<String>,
    pub account: Option<PerpAccount>,
    pub mark_px: Option<f64>,
    pub funding_hourly: Option<f64>,
    pub decision: Option<serde_json::Value>,
}

/// The body of a hedge preview: an LP agent (`lp_agent_id`) or a pool
/// (`chain`, `dex`, `pool_address`, with `capital_usd` or the planned
/// `deposit_x` and `deposit_y`). Unset fields are left out and the server
/// runs its defaults.
#[derive(Debug, Clone, Default, serde::Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HedgePreviewRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lp_agent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capital_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deposit_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deposit_y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volatile_share: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leverage: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub practice: Option<bool>,
}

/// The body of a hedge set: turn it on (`enabled`) or change its settings.
/// `band_pct` is percent of the target, 2 to 50; `practice` defaults on.
/// Leverage and practice are set when the hedge is made. Unset fields are
/// left out.
#[derive(Debug, Clone, Default, serde::Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HedgeSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leverage: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub band_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_change_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cooldown_secs: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub practice: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capital_usd: Option<f64>,
}

// 0.22.0: the Ponkfolio wallet data plane (`/dex/...`, no key) and the
// Payments agent (`/v1/pay...`, API key). Both serialize camelCase.

/// One network the Ponkfolio wallet holds and what Ponk's public reads and
/// swap path do there ([`Client::wallet_networks`](crate::Client::wallet_networks)).
///
/// `kind` is `solana`, `evm` or `bitcoin`; `evm_chain_id` the EIP-155 number
/// on an EVM network; `aliases` the other names the wallet calls accept.
/// `router` is who quotes a same-chain swap (`ponk` or `lifi`), `None` where
/// there is no same-chain swap (Bitcoin to Bitcoin is a send).
/// `quote_gas_coin_as` is `native`, or the token address the gas coin is
/// quoted by where it differs (Arc's USDC, by its ERC-20 view in 6 decimals).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletNetwork {
    pub id: Option<String>,
    pub name: Option<String>,
    pub kind: Option<String>,
    pub evm_chain_id: Option<u64>,
    pub aliases: Vec<String>,
    pub native_symbol: Option<String>,
    pub native_decimals: Option<u8>,
    pub explorer_url: Option<String>,
    pub portfolio: Option<bool>,
    pub same_chain_swap: Option<bool>,
    pub cross_chain: Option<bool>,
    pub router: Option<String>,
    pub quote_gas_coin_as: Option<String>,
}

/// A token as the wallet data plane names it. `address` is `native` for a
/// chain's gas coin (and for BTC).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletToken {
    pub chain: Option<String>,
    pub address: Option<String>,
    pub symbol: Option<String>,
    pub name: Option<String>,
    pub decimals: Option<u8>,
    pub logo_uri: Option<String>,
    pub verified: Option<bool>,
    pub tags: Vec<String>,
    pub warnings: Vec<String>,
}

/// One holding of one wallet on one chain.
///
/// `amount` is base units as a string. `usd_value` is `None` when the token
/// could not be priced: unknown, never zero. On a Bitcoin row `amount` is the
/// CONFIRMED balance in sats and `unconfirmed_sats` the net still in the
/// mempool, a signed integer string (negative while a spend is pending),
/// never added to `amount` or the totals.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletBalance {
    pub chain: Option<String>,
    pub wallet: Option<String>,
    pub token: Option<WalletToken>,
    pub amount: Option<String>,
    pub usd_value: Option<f64>,
    pub unconfirmed_sats: Option<String>,
}

/// How one requested chain was read: `ok`, `native_only` (only the gas coin;
/// `reason` says why), `unavailable` or `unsupported`.
/// `unpriced_tokens_omitted` counts tokens left out for having no price.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletChainStatus {
    pub chain: Option<String>,
    pub status: Option<String>,
    pub reason: Option<String>,
    pub unpriced_tokens_omitted: Option<u64>,
}

/// Every balance of the wallets asked about
/// ([`Client::wallet_portfolio`](crate::Client::wallet_portfolio)).
///
/// `total_usd` is `None` when no balance of the engine's chains could be
/// priced: unknown, never zero, never a partial sum. `by_chain` and
/// `by_protocol` are USD sums (`wallet` for plain holdings). `chains` has one
/// entry per requested chain; an unknown chain is an `unsupported` entry.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WalletPortfolio {
    pub total_usd: Option<f64>,
    pub balances: Vec<WalletBalance>,
    pub by_chain: std::collections::BTreeMap<String, f64>,
    pub by_protocol: std::collections::BTreeMap<String, f64>,
    pub claimable_fees_usd: Option<f64>,
    pub chains: Vec<WalletChainStatus>,
    /// Fields added after this version.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl WalletPortfolio {
    /// The read status of `chain`, or `None` when it was not asked for.
    pub fn chain_status(&self, chain: &str) -> Option<&WalletChainStatus> {
        self.chains.iter().find(|c| c.chain.as_deref() == Some(chain))
    }
}

/// One hop of a route.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapHop {
    pub venue: Option<String>,
    pub market: Option<String>,
    pub token_in: Option<String>,
    pub token_out: Option<String>,
    pub portion_bps: Option<u32>,
}

/// The network's cost of a route. Native amounts are whole-token decimal
/// strings; `None` is unknown, never zero.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapNetworkFee {
    pub gas_units: Option<String>,
    pub gas_cost_native: Option<String>,
    pub gas_cost_usd: Option<f64>,
    pub priority_fee_lamports: Option<String>,
    pub network_fee_native: Option<String>,
    pub network_fee_usd: Option<f64>,
}

/// Ponk's fee folded into a route, already out of `amount_out`. `amount` is
/// base units of `mint`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapPlatformFee {
    pub amount: Option<String>,
    pub bps: Option<u16>,
    pub mint: Option<String>,
}

/// One fee LI.FI lists. `included` fees are already out of `amount_out`;
/// the others are paid on top. `amount` is whole tokens of `symbol`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapLifiFee {
    pub name: Option<String>,
    pub amount: Option<String>,
    pub symbol: Option<String>,
    pub amount_usd: Option<f64>,
    pub percentage: Option<f64>,
    pub included: Option<bool>,
}

/// What a LI.FI route carries beside the common route fields.
/// `approval_address` is the spender an ERC-20 input approves.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapLifiRoute {
    pub tool: Option<String>,
    pub tool_name: Option<String>,
    pub tool_logo: Option<String>,
    pub bridge: Option<String>,
    pub cross_chain: Option<bool>,
    pub execution_duration_sec: Option<f64>,
    pub approval_address: Option<String>,
    pub fees: Vec<SwapLifiFee>,
    pub fees_not_included_usd: Option<f64>,
    pub from_amount_usd: Option<f64>,
    pub to_amount_usd: Option<f64>,
    pub ponk_fee_bps: Option<u16>,
    pub ponk_fee_usd: Option<f64>,
}

/// One way to fill a quote. `amount_out` and `min_amount_out` are base units
/// of the output, net of any platform fee; `min_amount_out` is what the
/// transaction guarantees after slippage. `price_impact_bps` is `None` on a
/// LI.FI route with no USD values to measure it. `raw` is the venue's own
/// payload, opaque to a client.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapRoute {
    pub venue: Option<String>,
    pub label: Option<String>,
    pub hops: Vec<SwapHop>,
    pub amount_out: Option<String>,
    pub min_amount_out: Option<String>,
    pub price_impact_bps: Option<i64>,
    pub fee: Option<SwapNetworkFee>,
    pub platform_fee: Option<SwapPlatformFee>,
    pub raw: Option<serde_json::Value>,
    pub lifi: Option<SwapLifiRoute>,
    /// Fields added after this version.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// A stored quote ([`Client::swap_quote`](crate::Client::swap_quote)).
///
/// `id` is what [`Client::prepare_swap`](crate::Client::prepare_swap) and
/// [`Client::swap_status`](crate::Client::swap_status) take. `engine` is
/// `lifi` on a LI.FI quote, `None` on Ponk's own router; `to_chain` and
/// `cross_chain` are set on a LI.FI quote. The quote expires `ttl_ms` after
/// `fetched_at`; a prepare after that answers 410 `quote_expired`.
/// `wallet_bound` (LI.FI) is true when the quote was taken for the paying
/// wallet and its receiving address.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapQuote {
    pub id: Option<String>,
    pub engine: Option<String>,
    pub chain: Option<String>,
    pub to_chain: Option<String>,
    pub cross_chain: Option<bool>,
    pub token_in: Option<WalletToken>,
    pub token_out: Option<WalletToken>,
    pub amount_in: Option<String>,
    pub slippage_bps: Option<u16>,
    pub routes: Vec<SwapRoute>,
    pub best_index: Option<usize>,
    pub fetched_at: Option<String>,
    pub ttl_ms: Option<u64>,
    pub wallet_bound: Option<bool>,
    /// Fields added after this version.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl SwapQuote {
    /// `routes[best_index]`, or `None` when the quote names none.
    pub fn best(&self) -> Option<&SwapRoute> {
        self.best_index.and_then(|i| self.routes.get(i))
    }
}

/// The check run before handing back a transaction: `status` `ok`, `failed`
/// or `skipped`; `reason` on a failure is `no_sol_for_fees`,
/// `insufficient_input`, `price_moved`, `route_stale` or `unknown`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapSimulation {
    pub status: Option<String>,
    pub detail: Option<String>,
    pub logs: Vec<String>,
    pub reason: Option<String>,
}

/// One EVM transaction to sign, in order: `step_type` `approval` or `swap`.
/// `value` is wei as a decimal string.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapEvmStep {
    pub step_type: Option<String>,
    pub to: Option<String>,
    pub data: Option<String>,
    pub value: Option<String>,
    pub gas_limit: Option<String>,
    pub chain_id_num: Option<u64>,
}

/// What a LI.FI prepare carries for following the swap. `status_path` is
/// the status URL path the source transaction id is appended to.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapTracking {
    pub quote_id: Option<String>,
    pub from_chain: Option<String>,
    pub to_chain: Option<String>,
    pub cross_chain: Option<bool>,
    pub tool: Option<String>,
    pub tool_name: Option<String>,
    pub bridge: Option<String>,
    pub execution_duration_sec: Option<f64>,
    pub to_address: Option<String>,
    pub min_amount_out: Option<String>,
    pub status_path: Option<String>,
}

/// UNSIGNED transactions for the caller's own wallet to sign
/// ([`Client::prepare_swap`](crate::Client::prepare_swap)). Ponk never signs
/// or broadcasts them.
///
/// `kind` says which fields are set: `solana` (`transaction_base64`, and
/// `last_valid_block_height` from Ponk's router), `evm` (`steps`, signed and
/// sent in order) or `bitcoin` (`psbt_hex`, the deposit address `to`,
/// `value_sats`). A LI.FI prepare also carries `simulation` and `lifi`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PreparedSwap {
    pub kind: Option<String>,
    pub transaction_base64: Option<String>,
    pub last_valid_block_height: Option<u64>,
    pub steps: Vec<SwapEvmStep>,
    pub psbt_hex: Option<String>,
    pub to: Option<String>,
    pub value_sats: Option<String>,
    pub simulation: Option<SwapSimulation>,
    pub lifi: Option<SwapTracking>,
    /// Fields added after this version.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// One side of a LI.FI transfer.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapLeg {
    pub chain: Option<String>,
    pub tx_hash: Option<String>,
    pub tx_link: Option<String>,
    pub amount: Option<String>,
    pub amount_decimal: Option<String>,
    pub symbol: Option<String>,
    pub token_address: Option<String>,
}

/// Where a LI.FI swap is ([`Client::swap_status`](crate::Client::swap_status)).
///
/// `state` is `pending` (in flight, not seen yet, or anything LI.FI cannot
/// say; never a loss), `done`, `partial` (a different token arrived),
/// `refunded` or `failed`. `sending.tx_hash` is always the source
/// transaction.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapStatus {
    pub state: Option<String>,
    pub lifi_status: Option<String>,
    pub substatus: Option<String>,
    pub message: Option<String>,
    pub tool: Option<String>,
    pub sending: Option<SwapLeg>,
    pub receiving: Option<SwapLeg>,
    pub explorer_link: Option<String>,
    pub from_chain: Option<String>,
    pub to_chain: Option<String>,
    pub cross_chain: Option<bool>,
}

impl SwapStatus {
    /// True once `state` will not change again.
    pub fn is_final(&self) -> bool {
        matches!(self.state.as_deref(), Some("done" | "partial" | "refunded" | "failed"))
    }
}

/// The Payments agent's own wallets.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayWallets {
    pub solana: Option<String>,
    pub base: Option<String>,
}

/// The Payments agent's Solana balances in whole tokens.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PaySolBalances {
    pub usdc: Option<f64>,
    pub sol: Option<f64>,
}

/// The Payments agent's Base balances in whole tokens.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayBaseBalances {
    pub usdc: Option<f64>,
    pub eth: Option<f64>,
}

/// The agent's balances; a figure that could not be read is `None` and
/// `reason` says why.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayBalances {
    pub solana: Option<PaySolBalances>,
    pub base: Option<PayBaseBalances>,
    pub reason: Option<String>,
}

/// One payee on the owner's list: `kind` `address` (with `chain`) or
/// `origin` (the site of an x402 resource).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayPayee {
    pub kind: Option<String>,
    pub value: Option<String>,
    pub chain: Option<String>,
    pub label: Option<String>,
}

/// Where a withdrawal of the agent goes, per network.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayWithdrawal {
    pub solana: Option<String>,
    pub base: Option<String>,
}

/// The limits the owner signed with their wallet. Set and changed only in
/// the Ponkfolio app.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayLimits {
    pub per_payment_cap_usd: Option<f64>,
    pub monthly_budget_usd: Option<f64>,
    pub payees: Vec<PayPayee>,
    pub chains: Vec<String>,
    pub expires_at: Option<String>,
    pub expired: Option<bool>,
    pub withdrawal: Option<PayWithdrawal>,
}

/// The account's Payments agent
/// ([`Client::payments_agent`](crate::Client::payments_agent)).
///
/// `status` is `active` or `paused`; `mandate` is `None` before the owner
/// set limits (every payment is refused until then). `budget_left_usd` is
/// `None` without limits.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayAgent {
    pub id: Option<String>,
    pub name: Option<String>,
    pub status: Option<String>,
    pub wallets: Option<PayWallets>,
    pub balances: Option<PayBalances>,
    pub mandate: Option<PayLimits>,
    pub spent_this_month_usd: Option<f64>,
    pub budget_left_usd: Option<f64>,
    pub pending_count: Option<i64>,
}

/// What an x402 resource answered once paid.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayResponse {
    pub status: Option<i32>,
    pub content_type: Option<String>,
    pub body: Option<String>,
}

/// What happened to one payment ([`Client::pay`](crate::Client::pay)).
///
/// `status`: `paid`; `pending_approval` (nothing paid; `approval_reason` is
/// `over_cap`, `over_budget` or `not_allowlisted`; the owner approves or
/// declines in the Ponkfolio app: read it with
/// [`Client::get_payment`](crate::Client::get_payment), never resend under a
/// new idempotency key); `refused` (nothing paid, `reason` says why);
/// `failed`; `unknown` (sent, not confirmed: read it before anything else).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayResult {
    pub id: Option<String>,
    pub status: Option<String>,
    pub reason: Option<String>,
    pub approval_reason: Option<String>,
    pub amount_usd: Option<f64>,
    pub chain: Option<String>,
    pub payee: Option<String>,
    pub label: Option<String>,
    pub signature: Option<String>,
    pub response: Option<PayResponse>,
}

impl PayResult {
    pub fn is_paid(&self) -> bool {
        self.status.as_deref() == Some("paid")
    }

    pub fn needs_approval(&self) -> bool {
        self.status.as_deref() == Some("pending_approval")
    }

    /// True when the outcome must be read before anything else is done.
    pub fn is_unknown(&self) -> bool {
        self.status.as_deref() == Some("unknown")
    }
}

/// A payment's network cost when known in advance.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PayNetworkFee {
    pub amount: Option<f64>,
    pub symbol: Option<String>,
}

/// One entry of the Payments agent's Activity log
/// ([`Client::list_payments`](crate::Client::list_payments),
/// [`Client::get_payment`](crate::Client::get_payment)).
///
/// `status` is the stored state: `pending_approval`, `approved` or `paying`
/// (in flight), `paid`, `refused`, `declined`, `expired`, `failed` or
/// `unknown`. `approval_message` is the exact text the owner signs, set only
/// while `pending_approval`. `fee_usd` is the Ponkfolio fee, in USDC.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Payment {
    pub id: Option<String>,
    pub source: Option<String>,
    pub chain: Option<String>,
    pub payee: Option<String>,
    pub label: Option<String>,
    pub origin: Option<String>,
    pub resource_url: Option<String>,
    pub amount_usd: Option<f64>,
    pub status: Option<String>,
    pub reason: Option<String>,
    pub approval_reason: Option<String>,
    pub cap_usd: Option<f64>,
    pub network_fee: Option<PayNetworkFee>,
    pub signature: Option<String>,
    pub explorer_url: Option<String>,
    pub approval_message: Option<String>,
    pub fee_usd: Option<f64>,
    pub created_at: Option<String>,
    pub decided_at: Option<String>,
    pub expires_at: Option<String>,
}
