//! A thin Rust client for the ponk public API: create and drive liquidity
//! agents on Solana, Ethereum, Arbitrum, Base, BNB Chain, Robinhood Chain and Elysium,
//! and Perpetuals agents on Hyperliquid, read their live positions, PnL and
//! fees, and move funds home. The EVM chains, venues, CAIP ids and the
//! fund-and-sign link are in [`evm`]; the Perpetuals vocabulary, the typed
//! trade and the high leverage warning are in [`perpetuals`].
//!
//! One method per endpoint, typed results, and no behaviour of its own. It
//! builds the request, sends it, maps the shared error envelope to
//! [`enum@Error`] and decodes the body. It never computes, rounds or fills in a
//! number the server did not send.
//!
//! ```no_run
//! #[tokio::main]
//! async fn main() -> Result<(), ponk::Error> {
//!     let key = std::env::var("PONK_API_KEY").expect("PONK_API_KEY");
//!     let ponk = ponk::Client::new(ponk::DEFAULT_BASE_URL, key)?;
//!
//!     let me = ponk.whoami().await?;
//!     println!("acting as {:?} with scope {:?}", me.wallet_address, me.scope);
//!
//!     for agent in ponk.list_agents().await? {
//!         let id = agent.id.clone().unwrap_or_default();
//!         let perf = ponk.agent_performance(&id).await?;
//!         // A null USD figure means "could not be priced", never zero, so
//!         // print a dash rather than a number you do not have.
//!         println!(
//!             "{:?} value {} pnl {}",
//!             agent.name,
//!             perf.current_value_usd.as_deref().unwrap_or("-"),
//!             perf.pnl_usd.as_deref().unwrap_or("-"),
//!         );
//!     }
//!     Ok(())
//! }
//! ```
//!
//! # What a key cannot do
//!
//! Three limits are structural. They are properties of how custody works in
//! ponk, not settings that can be turned off.
//!
//! * It cannot sign with your connected wallet. Non-custodial actions still
//!   need your signature in the app. This crate can read their state, not
//!   produce the signature.
//! * It cannot mint a custody mandate, and it cannot revoke one. The mandate
//!   is a wallet signature over an exact canonical text, and that signature
//!   can only be produced in the ponk app with your wallet connected. What a
//!   `trade` key CAN do is use a mandate that already exists:
//!   [`Client::set_autonomous`] with `true` turns autonomous signing on for an
//!   agent whose own agent wallet holds an active, unexpired mandate, and with
//!   `false` turns it off at any time. Turning it off does not revoke the
//!   mandate, so a later `true` can re-arm the agent until the mandate
//!   expires. Revoking the mandate itself happens in the app.
//! * It cannot act on an agent that holds no wallet of its own.
//!   [`Client::compound`], [`Client::withdraw`], [`Client::exit`] and
//!   [`Client::agent_wallet`] operate on the isolated wallet an autonomous
//!   agent owns. A self-custody agent has no such wallet, so those four do not
//!   apply to it. Reads, pause, resume, dry-run and mode do.
//!
//! [`Client::withdraw`] and [`Client::exit`] have no destination parameter and
//! cannot be given one. The server locks the destination to the wallet that
//! owns the agent. A stolen key can move your funds home. It cannot move them
//! anywhere else.
//!
//! # The mandate expires, and that is the failure to design for
//!
//! A mandate carries a hard expiry, and the grant the app asks you to sign
//! runs 30 days by default. Lapsing is a pure clock fact: no transaction and no
//! on-chain state change. The agent keeps running and every signature it asks
//! for is denied, so what you see from here is an agent that quietly stopped
//! compounding, claiming and recentering with its funds still deployed. The
//! symptom is silence, not an error. Three consequences for your code:
//!
//! * A fund call can return `Ok` and still have done nothing.
//!   [`Client::compound`] returns `Err` only for an HTTP failure, and a
//!   mandate denial is not one: it arrives as a 200 carrying a FAILED
//!   [`ActionReceipt`]. Check `status`, `action_status` and `error_message`,
//!   and read `signature == None` as "nothing reached the chain". Never read
//!   `Ok` as success on a fund route.
//! * Watch the expiry yourself. [`Client::agent_mandate`] returns the live
//!   mandate with `expires_at`, `seconds_remaining` (negative once lapsed) and
//!   `status` (`active` or `expired`). For a push instead of a poll, register
//!   a webhook from a signed-in session (`POST /me/webhooks`) for
//!   `mandate_expiring` and `mandate_expired`, and check each delivery with
//!   [`webhooks::verify`]. The server warns from five
//!   days ahead and keeps reminding for fourteen days after expiry.
//! * A lapsed mandate can never trap your funds. [`Client::withdraw`] and
//!   [`Client::exit`] are user-initiated and deliberately bypass the mandate,
//!   so both keep working after it expires. Renewing it needs a fresh wallet
//!   signature in the app.
//!
//! # Perpetuals
//!
//! A Perpetuals agent is one typed trade on Hyperliquid:
//! [`Client::create_perp_agent`] with a [`perpetuals::PerpTrade`] (coin,
//! `long` or `short`, leverage, the USDC it trades with, a stop that is always
//! set). The server builds the ticket from live prices and refuses one its
//! gates refuse, with a sentence. Leverage goes up to the market's own
//! maximum. Above 10x, or when the stop leaves liquidation closer than twice
//! its own distance (the stop-room warning), the server asks for the agent's
//! name, typed by the user after the warnings, in
//! [`perpetuals::PerpTrade::confirmation_text`]: one name acknowledges both.
//! The preview is the authority on whether it is needed
//! ([`perpetuals::needs_confirmation`] takes it, and its
//! `confirmation_warnings` says what the name acknowledges), and the preview
//! and the new agent carry what the confirm step warns about in `warnings`. A key creates the agent and can
//! preview, close, tighten the stop, pause, resume and exit it, but the agent
//! trades nothing until its owner authorizes it in the app with their wallet
//! and funds its Hyperliquid account: both are wallet signatures, which a key
//! never makes. Practice mode runs on live mainnet prices and sends nothing.
//! The markets board, candles, funding history and any 0x wallet's
//! Hyperliquid positions and PnL are public reads that need no key.
//!
//! # Scope
//!
//! This crate covers the key-authenticated `/v1` API (agents, their value
//! history and decision record, sharing to the leaderboard, follows, points
//! and referrals) plus the public reads that need no key at all
//! ([`Client::health`], [`Client::pool`], [`Client::range_cost`],
//! [`Client::pool_history`], [`Client::ponk_perks`], the Top Ponkillionaires board
//! [`Client::leaderboard`], [`Client::public_agent`] and its value history,
//! the points board and [`Client::resolve_referral`]), the pool market lists
//! ([`Client::hot_pools`], [`Client::opportunities`], which covers Meteora
//! DLMM, Meteora DAMM v2, Orca Whirlpools and Raydium CLMM in one board, and
//! [`Client::dlmm_pools`]), the public self-custody LP builders that return
//! an UNSIGNED transaction for a named owner ([`Client::damm_v2_open_prepare`],
//! [`Client::damm_v2_claim_prepare`], [`Client::lp_add_liquidity_prepare`],
//! [`Client::lp_withdraw_prepare_public`]), the agent fleet
//! ([`Client::create_agents`], [`Client::fund_prepare`], which returns
//! UNSIGNED transfers for your wallet to sign, [`Client::fleet_all`],
//! [`Client::exit_agents`]) and the account parity routes (portfolio,
//! transactions, fees, notifications, recommendations, presets), and, behind the default
//! `webhooks` feature, receiver-side verification of webhook deliveries in
//! [`webhooks`]. The rest of the server's surface, the session-authenticated
//! app routes (including registering webhooks and minting API keys) and the
//! wallet-signed Meteora transaction
//! builders, needs a wallet session rather than a key, so it is out of scope
//! here.

#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]

mod client;
mod error;
pub mod evm;
mod models;
pub mod perpetuals;
#[cfg(feature = "webhooks")]
pub mod webhooks;

pub use client::{
    CallsFeedQuery, Client, ClientBuilder, OpenCostQuery, PayRequest, PrepareSwapRequest,
    SocialStream, SwapQuoteRequest, WalletFeedQuery, XFeedQuery, DEFAULT_BASE_URL,
    DEFAULT_FUND_TIMEOUT, DEFAULT_TIMEOUT, JUPITER_SESSION_HEADER, MAX_PORTFOLIO_WALLETS,
};
pub use error::{ApiError, Error, ErrorKind};
pub use models::{
    PayAgent, PayBalances, PayBaseBalances, PayLimits, PayNetworkFee, PayPayee, PayResponse,
    PayResult, PaySolBalances, PayWallets, PayWithdrawal, Payment, PreparedSwap, SwapEvmStep,
    SwapHop, SwapLeg, SwapLifiFee, SwapLifiRoute, SwapNetworkFee, SwapPlatformFee, SwapQuote,
    SwapRoute, SwapSimulation, SwapStatus, SwapTracking, WalletBalance, WalletChainStatus,
    WalletNetwork, WalletPortfolio, WalletToken,
};
pub use models::{
    PerpAccount, PerpAgent, PerpAgentConfig, PerpAgentRow, PerpBalances, PerpBoard, PerpBook,
    PerpBookMarket, PerpBookRow, PerpCandle, PerpCandles, PerpCreated, PerpDecision,
    PerpDecisionCode, PerpExit, PerpExitCard, PerpExitState, PerpFeeLeg, PerpFeeRates, PerpFill,
    PerpFleet, PerpFleetFunding, PerpFleetPlan, PerpFleetPosition, PerpFleetRow, PerpFleetStop,
    PerpFleetTotals, PerpFundingHistory, PerpFundingPayment, PerpFundingRecord, PerpLedger,
    PerpMarket, PerpMarketRead, PerpOrder, PerpOwnerAnswer, PerpAcknowledged, PerpParse, PerpPlanLeg,
    PerpPlanTotals, PerpPnlLine, PerpPosition, PerpPositionNow, PerpPreview, PerpRealized,
    PerpStopAnswer, PerpTicket, PerpWallet, PerpWalletPnl, PerpWithdrawal,
};
pub use models::{
    ExitFeeQuote, Hedge, HedgeLink, HedgePreview, HedgePreviewRequest, HedgeSet, HedgeSettings,
    OrderRule, OrderRuleLink, OrderRules, PerpRules, PerpSolDeposit, PerpSolFundingQuote,
    PerpSolFundingSent, PerpSolPayout, PonkNextTier, PonkTierInfo, PonkTierRate,
    PositionCloseCard, RulesCheck, RulesSaved,
};
pub use models::{
    PerpBookLevel, PerpOrderBook, PerpResult, PerpResultIdentity, PerpResults, PerpResultsSummary,
    PerpSolFunding, PerpSolanaPayout,
};
pub use models::{
    Absence, AgentPositions, FarmRewardMint, Observed, PositionDetail, PositionEnvelope,
    PositionSummary, Registry, RegistryChain, RegistryVenue, RewardLine, TokenLabel, ViewerCounts,
    WalletHistory, WalletHistoryPoint,
};
pub use models::{
    CallersBoard, CallsFeed, EvmLegShape, FeedChains, FeedPrefs, RecapBestAgent, WalletEvmSource,
    WeeklyRecap, XPostToken,
};
pub use models::{
    EvmBoard, EvmBoardStatus, EvmChain, EvmChains, EvmFarm, EvmFleet, EvmFleetAgent, EvmHook,
    EvmOpenCost, EvmPlan, EvmPlanAgent, EvmPlanAlternative, EvmPlanChain, EvmPlanDropped,
    EvmPlanLeg, EvmPool, EvmReceived, EvmToken, EvmWindows, FarmRewards,
};
pub use models::{
    ActionLog, ActionReceipt, Agent, AgentCopy, AgentPerformance, AgentPosition, AgentWallet,
    AutonomousView, BinShare, ClaimPayout, ClaimPayoutToken, ComponentStatus, CreatorDashboard,
    CreatorDay, CreatorTotals, ExitSnapshot, FeeRates, Follow, Follows, HandleCheck, Health,
    HealthChecks, Leaderboard, LeaderboardRow, LinkRevoked, Mandate, MyPoints, NewAgent,
    PointsEntry, PointsLeaderboard, PointsSeason, PonkPerks, PoolSnapshot, Position, PublicAgent,
    PublicLink, PublicReferral, RangeCostQuote, Referral, ReferralCode, TokenAmount, ValueHistory,
    WhoAmI, Withdrawal,
};
pub use models::{
    ActionCosts, AgentProof, AgentWalletCreated, CalendarDay, CostLeg, FeeEvent, FeeSummary, Fleet,
    FleetBatch, FleetBatchItem, FleetRow, FundItem, FundPlan, FundRequest, FundTransaction,
    FundTransfer, NewPreset, Notification, NotifySettings, Portfolio, PortfolioHistory,
    PortfolioHistoryPoint, PortfolioPosition, PortfolioSeriesPoint, Preset, ProofAction,
    RangeHistory, RangePoint, ReadAll, RebalanceReceipt, RebalanceRequest, Recommendation,
    RiskEvent, TimeInRange, Transaction, UnreadCount,
};
pub use models::{
    AgentVisibility, BatchOutcome, BatchResult, Call, CallPreview, CardLook, CopyFollow,
    CopyFollows, CopyLog, CopyLogEntry, CopyReferralAttach, CopyReferralOffer, DcaBand,
    DepositCraft, FollowLeader, FollowOffer, FollowStatus, JupiterChallenge, JupiterSession,
    LeaderboardPrivacy, LogsCleared, MarkedTx, NotCopied, OrderBatch, OrderBatchItem,
    OrderCancel, OrderCreated, OrderIntent, OrderPlan, OrderRef, Prepared, PresetRank,
    PrivacyRequest, PushSettings, PushTest, RankRequest, StrandedPositions, TelegramShared,
    TelegramStatus, WalletFollow, WalletFollowRequest,
};
pub use models::{
    ActivityEvent, AgentsActivity, CuratedWallet, CuratedWallets, LastWeek, PonkillionairesWeek,
    ReferralProgramme, ReferralTier, ReferralTierStep, TrackedWalletRef, WalletActivity,
    WalletEvent, WalletFeed, WalletLeg, WalletSource, WeekPrize, WeekStanding, WeekWinner,
    XAccount, XAuthor, XCaller, XCallers, XDirectory, XDirectoryEntry, XEvent, XEventPost, XFeed,
    XFeedItem, XFirstCall, XMetrics, XPost, XSource, XToken, XTokenMention, XTokenRef, XTrending,
    XTrendingToken,
};
pub use models::{
    BoardPool, BoardToken, DlmmPool, DlmmPoolPage, DlmmToken, OppBoard, OppPool, OppSources,
    OppToken, PoolBoard, PoolHistory, PoolHistoryCurrent, PoolHistoryEdge, PoolHistoryOmitted,
    PoolHistoryPoint, PoolHistorySource, PoolHistorySources, PoolHistoryWindow,
};
pub use models::{
    ActivityRow, CopilotFleet, CopilotFleetSummary, CopilotParse, CopilotPlan, CopilotReplay,
    CopilotStart, CopyAction, ExitToSol, FollowState, MandateRow, Mandates, MyFollow, MyFollowing,
    OpenPosition, PeopleBoard, PeopleList, PeopleSearch, Person, PersonBoardRow, PersonPositions,
    Privacy, PrivacySettings, Profile, RecommendedPerson, Recommendations, SearchHit, SocialFeed,
    StreamEvent, TopCalls, TrackedLp, TrackedLps, WalletPnl, XAccountCard,
};
