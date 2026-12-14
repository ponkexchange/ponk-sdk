//! The HTTP client: one method per endpoint, and nothing else.

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::{ApiError, Error};
use crate::models::*;

/// Production. Pass a different base URL to reach another environment.
pub const DEFAULT_BASE_URL: &str = "https://ponk.exchange/api";

/// Read and control calls. Anything slower than this is a bug on the server.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// `compound`, `withdraw` and `exit` send several transactions and wait for
/// each confirmation, so they get their own, longer timeout.
pub const DEFAULT_FUND_TIMEOUT: Duration = Duration::from_secs(180);

/// The header that carries the caller's Jupiter access token on the order
/// calls. The token is sent on the one request it is given to, never stored.
pub const JUPITER_SESSION_HEADER: &str = "x-jupiter-session";

type Result<T> = std::result::Result<T, Error>;

/// A client for the ponk public API.
///
/// Cheap to clone: it shares one connection pool.
#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    base_url: String,
    /// The web app's origin, for the handful of boards the app serves itself
    /// rather than through the API (`/pools/board`, `/discover/feed`). Derived
    /// from `base_url` by default; see [`ClientBuilder::web_url`]. Requests to
    /// it never carry the API key: every board on it is public, and a custom
    /// pair of origins must not leak the key across them.
    web_url: String,
    api_key: Option<String>,
    timeout: Duration,
    fund_timeout: Duration,
}

impl Client {
    /// Construct with the base URL and an API key.
    ///
    /// ```no_run
    /// # fn main() -> Result<(), ponk::Error> {
    /// let ponk = ponk::Client::new(ponk::DEFAULT_BASE_URL, std::env::var("PONK_API_KEY").unwrap())?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Result<Self> {
        Self::builder(base_url).api_key(api_key).build()
    }

    /// Construct without a key, for the endpoints that need none: [`health`],
    /// [`pool`], [`range_cost`], [`pool_history`], [`ponk_perks`], the public
    /// boards and the public self-custody LP builders (for example
    /// [`damm_v2_open_prepare`]). Every key-authenticated method will get a
    /// 401.
    ///
    /// [`health`]: Client::health
    /// [`pool`]: Client::pool
    /// [`range_cost`]: Client::range_cost
    /// [`pool_history`]: Client::pool_history
    /// [`ponk_perks`]: Client::ponk_perks
    /// [`damm_v2_open_prepare`]: Client::damm_v2_open_prepare
    pub fn public(base_url: impl Into<String>) -> Result<Self> {
        Self::builder(base_url).build()
    }

    /// Set the key, the timeouts or the underlying `reqwest::Client`.
    pub fn builder(base_url: impl Into<String>) -> ClientBuilder {
        ClientBuilder {
            base_url: base_url.into(),
            web_url: None,
            api_key: None,
            timeout: DEFAULT_TIMEOUT,
            fund_timeout: DEFAULT_FUND_TIMEOUT,
            http: None,
        }
    }

    /// The base URL this client sends to, without a trailing slash.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The web app origin the pool boards are read from, without a trailing
    /// slash. By default the base URL with its `/api` suffix removed.
    pub fn web_url(&self) -> &str {
        &self.web_url
    }

    /// The timeout used by [`Client::compound`], [`Client::withdraw`] and
    /// [`Client::exit`].
    pub fn fund_timeout(&self) -> Duration {
        self.fund_timeout
    }

    // -- public, no key required ------------------------------------------

    /// `GET /health`. Whether the API and its database and RPC are up.
    ///
    /// A degraded API answers 503 with the full report of which component is
    /// down, and that report is the point of the call, so this returns it
    /// rather than failing. Check `status` (`ok` or `degraded`) and
    /// `checks.database.healthy` / `checks.helius.healthy`.
    pub async fn health(&self) -> Result<Health> {
        let request = self.http.get(self.url("/health")).timeout(self.timeout);
        self.send(request, "/health", &[503]).await
    }

    /// `GET /pools/{dex}/{address}`. One pool, decoded from chain.
    ///
    /// `dex` is `meteora_dlmm`, `meteora_damm_v2`, `orca`, `ponk_clouds` or
    /// `raydium`. This route is rate limited per IP (a 429 past the limit): it
    /// spends the same RPC budget the live agents use. `sell_warning` and
    /// `mispricing_warning` on the result are advice to show beside the pool,
    /// never a refusal.
    pub async fn pool(&self, dex: &str, address: &str) -> Result<PoolSnapshot> {
        self.get(&format!("/pools/{}/{}", seg(dex), seg(address)))
            .await
    }

    /// `GET /pools/{dex}/{address}/range-cost?bins={total_bins}`. What a range
    /// of `total_bins` bins, centred on the active bin, costs to open.
    ///
    /// Meteora DLMM only: any other `dex` answers 422, because its account
    /// model would make this arithmetic a fabricated number. `total_bins` of 0
    /// answers 400. A width past the venue's ceiling is clamped rather than
    /// refused, and `clamped` says so. Rate limited per IP, like [`pool`].
    ///
    /// [`pool`]: Client::pool
    pub async fn range_cost(
        &self,
        dex: &str,
        address: &str,
        total_bins: u32,
    ) -> Result<RangeCostQuote> {
        self.get(&format!(
            "/pools/{}/{}/range-cost?bins={total_bins}",
            seg(dex),
            seg(address)
        ))
        .await
    }

    /// `GET /public/pools/{dex}/{address}/history?resolution=&buckets=`. One
    /// pool's volume, fees, fee rate and TVL per bucket, each field's source
    /// named in `sources`, plus the LVR edge where ponk measured it recently.
    ///
    /// `dex` is `meteora_dlmm`, `orca` or `raydium`; any other venue answers
    /// 422. `resolution` is `day` (default 30 buckets, at most 90) or `hour`
    /// (default 48, at most 96); a count outside that answers 400. The
    /// in-progress bucket is never served, and a bucket no source has a figure
    /// for is absent rather than zero. No key needed; rate limited per IP.
    /// [`Client::pool_history_keyed`] reads the same body on the key's budget.
    pub async fn pool_history(
        &self,
        dex: &str,
        address: &str,
        resolution: Option<&str>,
        buckets: Option<u32>,
    ) -> Result<PoolHistory> {
        self.get(&pool_history_path("/public/pools", dex, address, resolution, buckets))
            .await
    }

    /// `GET /v1/pools/{dex}/{address}/history`: [`Client::pool_history`] on
    /// the API key's budget instead of the per-IP limit. Needs a key.
    pub async fn pool_history_keyed(
        &self,
        dex: &str,
        address: &str,
        resolution: Option<&str>,
        buckets: Option<u32>,
    ) -> Result<PoolHistory> {
        self.get(&pool_history_path("/v1/pools", dex, address, resolution, buckets))
            .await
    }

    /// `GET /public/ponk/perks/{address}`. What fees a wallet pays.
    ///
    /// Reads only the wallet's public $PONK balance. Works for any wallet,
    /// with no key and no signature.
    pub async fn ponk_perks(&self, wallet_address: &str) -> Result<PonkPerks> {
        self.get(&format!("/public/ponk/perks/{}", seg(wallet_address)))
            .await
    }

    /// `GET /public/agents-leaderboard?window=`. Top Ponkillionaires: every
    /// agent its owner chose to share, ranked against holding.
    ///
    /// `window` is `24h`, `7d`, `30d` or `all` (`None` takes the server
    /// default). No key needed; rate limited per IP. Each row carries `copy`,
    /// so a row can be copied with [`AgentCopy::to_new_agent`] and
    /// [`Client::create_agent`] without a second read.
    pub async fn leaderboard(&self, window: Option<&str>) -> Result<Leaderboard> {
        self.get(&with_query("/public/agents-leaderboard", &[("window", window.map(str::to_string))]))
            .await
    }

    /// [`Client::leaderboard`] on the chains asked for: `chains` is a list of
    /// chain ids ([`crate::evm::CHAINS`]; `bnb` is sent as `bsc`) or
    /// `["all"]`; `None` is every chain. Under a filter the rows on other
    /// chains are dropped, `rank` is numbered again from 1 and `totals` are
    /// those of the rows kept; [`Leaderboard::chains`] says which chains the
    /// answer covers. An unknown id is [`Error::InvalidArgument`] before a
    /// request.
    pub async fn leaderboard_on(&self, window: Option<&str>, chains: Option<&[&str]>) -> Result<Leaderboard> {
        self.get(&with_query(
            "/public/agents-leaderboard",
            &[("window", window.map(str::to_string)), ("chains", chains_param(chains)?)],
        ))
        .await
    }

    /// `GET /public/agents/{slug}`. A shared agent's public profile. 404 for
    /// an unknown slug, 410 for one its owner stopped sharing.
    pub async fn public_agent(&self, slug: &str) -> Result<PublicAgent> {
        self.get(&format!("/public/agents/{}", seg(slug))).await
    }

    /// `GET /public/agents/{slug}/value-history?range=`. The profile's value
    /// chart. A link that hides USD answers 404.
    pub async fn public_agent_value_history(
        &self,
        slug: &str,
        range: Option<&str>,
    ) -> Result<ValueHistory> {
        self.get(&with_query(
            &format!("/public/agents/{}/value-history", seg(slug)),
            &[("range", range.map(str::to_string))],
        ))
        .await
    }

    /// `GET /public/points/leaderboard?limit&offset`. The points season board,
    /// signed out. Handles are referral codes, never wallets.
    pub async fn public_points_leaderboard(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<PointsLeaderboard> {
        self.get(&with_query(
            "/public/points/leaderboard",
            &[
                ("limit", limit.map(|n| n.to_string())),
                ("offset", offset.map(|n| n.to_string())),
            ],
        ))
        .await
    }

    /// `GET /public/referral/{code}`. Whether a referral code or handle
    /// exists (404 when it does not). Reveals no wallet and no figure.
    pub async fn resolve_referral(&self, code: &str) -> Result<PublicReferral> {
        self.get(&format!("/public/referral/{}", seg(code))).await
    }

    /// `GET /public/registry`. What every chain and venue can do: chains,
    /// live product kinds with their owner actions, the capability ids, and
    /// every venue with its geometry, farm and support matrix per chain. Ask
    /// it instead of carrying a venue list:
    /// `registry.supports_on("pancakeswap_infinity_bin", "bsc", "auto_compound")`.
    pub async fn registry(&self) -> Result<Registry> {
        self.get("/public/registry").await
    }

    /// `GET /public/wallet/{address}/history?range=`. Any Solana wallet's LP
    /// value over time, from the priced readings of the positions ponk
    /// tracks for it, each counted once. A bucket where a position went
    /// unread is a gap (`value_usd` `None`), never a partial sum. Value only;
    /// `range` is `24h`, `7d`, `30d`, `90d` or `all`.
    pub async fn wallet_history(&self, address: &str, range: Option<&str>) -> Result<WalletHistory> {
        self.get(&with_query(
            &format!("/public/wallet/{}/history", seg(address)),
            &[("range", range.map(str::to_string))],
        ))
        .await
    }

    /// `GET /public/agents-activity`. What the board's agents are doing now:
    /// confirmed actions of the last 24 hours and every live hold, with the
    /// reason and the check count. Same agents and privacy as the
    /// leaderboard; no event carries an id, a slug, a name or a wallet.
    pub async fn agents_activity(&self) -> Result<AgentsActivity> {
        self.get("/public/agents-activity").await
    }

    /// `GET /public/ponkillionaires/week`. This week's race for the top three
    /// (a lower agent fee rate for the following week plus points) and last
    /// week's winners.
    pub async fn ponkillionaires_week(&self) -> Result<PonkillionairesWeek> {
        self.get("/public/ponkillionaires/week").await
    }

    // -- X Tracker, public ---------------------------------------------------

    /// `GET /public/x/feed`. The curated X accounts' posts and events, newest
    /// first. See [`XFeedQuery`] for the filters.
    pub async fn x_feed(&self, query: &XFeedQuery) -> Result<XFeed> {
        self.get(&with_query("/public/x/feed", &query.params()?)).await
    }

    /// `GET /public/x/trending?window=&limit=`. Tokens trending on X with
    /// their first caller. `window` is `1h` (default) or `24h`; `limit` 1 to 50.
    pub async fn x_trending(&self, window: Option<&str>, limit: Option<i64>) -> Result<XTrending> {
        self.get(&with_query(
            "/public/x/trending",
            &[
                ("window", window.map(str::to_string)),
                ("limit", limit.map(|n| n.to_string())),
            ],
        ))
        .await
    }

    /// `GET /public/x/callers?days=`. The caller leaderboard (1 to 90 days,
    /// default 30), ranked by median 24h multiple, then by calls.
    pub async fn x_callers(&self, days: Option<i64>) -> Result<XCallers> {
        self.get(&with_query("/public/x/callers", &[("days", days.map(|n| n.to_string()))]))
            .await
    }

    /// [`Client::x_trending`] ranked over mentions on `chains` only (chain
    /// ids, or `["all"]`; `None` is every chain).
    pub async fn x_trending_on(
        &self,
        window: Option<&str>,
        limit: Option<i64>,
        chains: Option<&[&str]>,
    ) -> Result<XTrending> {
        self.get(&with_query(
            "/public/x/trending",
            &[
                ("window", window.map(str::to_string)),
                ("limit", limit.map(|n| n.to_string())),
                ("chains", chains_param(chains)?),
            ],
        ))
        .await
    }

    /// [`Client::x_callers`] on `chains` only: a caller's record under a
    /// chain is their calls on it.
    pub async fn x_callers_on(&self, days: Option<i64>, chains: Option<&[&str]>) -> Result<XCallers> {
        self.get(&with_query(
            "/public/x/callers",
            &[("days", days.map(|n| n.to_string())), ("chains", chains_param(chains)?)],
        ))
        .await
    }

    /// `GET /public/calls`. The Ponk Calls feed, newest first. `source` is
    /// `ponk` (default), `x` or `all`; `before` an RFC 3339 cursor. Public.
    pub async fn calls_feed(
        &self,
        source: Option<&str>,
        mint: Option<&str>,
        before: Option<&str>,
        limit: Option<i64>,
    ) -> Result<serde_json::Value> {
        self.get(&with_query(
            "/public/calls",
            &[
                ("source", source.map(str::to_string)),
                ("mint", mint.map(str::to_string)),
                ("before", before.map(str::to_string)),
                ("limit", limit.map(|n| n.to_string())),
            ],
        ))
        .await
    }

    /// `GET /public/calls?...` with every filter, typed. See
    /// [`CallsFeedQuery`]: `mint` takes a Solana mint or an EVM token id,
    /// `wallet` one caller, `chains` the chains of the called tokens. Each
    /// call carries its `chain`.
    pub async fn calls_feed_with(&self, query: &CallsFeedQuery) -> Result<CallsFeed> {
        self.get(&with_query("/public/calls", &query.params()?)).await
    }

    /// `GET /public/calls/callers`. The callers board. Public.
    pub async fn callers_board(&self, days: Option<i64>, source: Option<&str>) -> Result<serde_json::Value> {
        self.get(&with_query(
            "/public/calls/callers",
            &[("days", days.map(|n| n.to_string())), ("source", source.map(str::to_string))],
        ))
        .await
    }

    /// [`Client::callers_board`] on `chains` only (a caller's record under a
    /// chain is their calls on it), typed.
    pub async fn callers_board_on(
        &self,
        days: Option<i64>,
        source: Option<&str>,
        chains: Option<&[&str]>,
    ) -> Result<CallersBoard> {
        self.get(&with_query(
            "/public/calls/callers",
            &[
                ("days", days.map(|n| n.to_string())),
                ("source", source.map(str::to_string)),
                ("chains", chains_param(chains)?),
            ],
        ))
        .await
    }

    /// `GET /public/calls/caller/{who}`. One caller's profile and calls. Public.
    pub async fn caller(&self, who: &str) -> Result<serde_json::Value> {
        self.get(&format!("/public/calls/caller/{}", seg(who))).await
    }

    /// `GET /public/x/token/{mint}`. Every tracked mention of one token.
    /// `mint` is a Solana mint or an EVM token id
    /// ([`crate::evm::token_id`]); the colons of an EVM id are
    /// percent-encoded in the path. The answer carries `chain` and, on an EVM
    /// token, `price_source`. 400 for a string that is not a token id.
    pub async fn x_token(&self, mint: &str) -> Result<XToken> {
        self.get(&format!("/public/x/token/{}", seg(mint))).await
    }

    /// `GET /public/x/accounts`. The curated account directory and its categories.
    pub async fn x_accounts(&self) -> Result<XDirectory> {
        self.get("/public/x/accounts").await
    }

    /// `GET /public/x/status`. The feed source's state.
    pub async fn x_status(&self) -> Result<XSource> {
        self.get("/public/x/status").await
    }

    // -- Wallet Tracker, public ----------------------------------------------

    /// `GET /public/wallets/feed`. The curated wallets' swaps and LP actions,
    /// merged. See [`WalletFeedQuery`] for the filters.
    pub async fn wallets_feed(&self, query: &WalletFeedQuery) -> Result<WalletFeed> {
        self.get(&with_query("/public/wallets/feed", &query.params()?)).await
    }

    /// `GET /public/wallets/defaults`. The curated wallet list.
    pub async fn wallets_defaults(&self) -> Result<CuratedWallets> {
        self.get("/public/wallets/defaults").await
    }

    /// `GET /public/wallets/status`. The chain reader's state.
    pub async fn wallets_status(&self) -> Result<WalletSource> {
        self.get("/public/wallets/status").await
    }

    /// `GET /public/wallets/{address}/activity`. Any wallet's recent swaps and
    /// LP actions. `address` is a Solana address or an EVM `0x` address (one
    /// wallet on all five EVM chains). From the tracker when it stores the
    /// wallet (`mode` `tracked`); a Solana wallet it does not store is read
    /// from chain (`live`, one page); an EVM wallet is read once it is
    /// tracked, and until then answers `untracked` with no items. Rate
    /// limited per IP. `query.wallet` is ignored here.
    pub async fn wallet_activity(&self, address: &str, query: &WalletFeedQuery) -> Result<WalletActivity> {
        let q = WalletFeedQuery { wallet: None, ..query.clone() };
        self.get(&with_query(&format!("/public/wallets/{}/activity", seg(address)), &q.params()?))
            .await
    }

    // -- identity ----------------------------------------------------------

    /// `GET /v1/me`. The first call any integration should make.
    pub async fn whoami(&self) -> Result<WhoAmI> {
        self.get("/v1/me").await
    }

    // -- agents, read ------------------------------------------------------

    /// `GET /v1/agents`. Every agent this key's wallet owns.
    pub async fn list_agents(&self) -> Result<Vec<Agent>> {
        self.get("/v1/agents").await
    }

    /// `GET /v1/agents/{id}`. A foreign or missing id is 404 alike, so the API
    /// never confirms that another account's agent exists.
    pub async fn get_agent(&self, agent_id: &str) -> Result<Agent> {
        self.get(&format!("/v1/agents/{}", seg(agent_id))).await
    }

    /// `GET /v1/agents/{id}/performance`. Live value, PnL, fees and IL.
    pub async fn agent_performance(&self, agent_id: &str) -> Result<AgentPerformance> {
        self.get(&format!("/v1/agents/{}/performance", seg(agent_id)))
            .await
    }

    /// `GET /v1/agents/{id}/position`. The live on-chain range.
    pub async fn agent_position(&self, agent_id: &str) -> Result<AgentPosition> {
        self.get(&format!("/v1/agents/{}/position", seg(agent_id)))
            .await
    }

    /// `GET /v1/agents/{id}/wallet`. The agent's own managed wallet.
    /// Autonomous agents only.
    ///
    /// For an agent on an EVM chain the answer is the EVM view
    /// ([`AgentWallet::is_evm`]): the deposit address, the gas coin and its
    /// balances in wei and USD, the one withdrawal address and
    /// `mandate_status`. A 404 until the wallet exists;
    /// [`Client::create_agent_wallet`] creates it.
    pub async fn agent_wallet(&self, agent_id: &str) -> Result<AgentWallet> {
        self.get(&format!("/v1/agents/{}/wallet", seg(agent_id)))
            .await
    }

    /// `GET /v1/agents/{id}/mandate`. The custody mandate the agent is
    /// signing under: what ponk may do for it, the caps, and when the
    /// authority runs out.
    ///
    /// The expiry is the thing to watch. A lapsed mandate produces no error
    /// anywhere: the agent keeps ticking and every signature it asks for is
    /// denied. `status == "expired"` or a negative `seconds_remaining` is how
    /// you find out. A 404 means the agent has no active grant, which reads
    /// as "not autonomous".
    ///
    /// For an older agent with no wallet of its own this reads the legacy
    /// per-user shared wallet's mandate. [`set_autonomous`] never uses that
    /// one: enabling needs a mandate on the agent's OWN wallet.
    ///
    /// [`set_autonomous`]: Client::set_autonomous
    pub async fn agent_mandate(&self, agent_id: &str) -> Result<Mandate> {
        self.get(&format!("/v1/agents/{}/mandate", seg(agent_id)))
            .await
    }

    /// `GET /v1/positions`. Every LP position the wallet holds, agent-managed
    /// or not, re-read from chain on each call.
    pub async fn list_positions(&self) -> Result<Vec<Position>> {
        self.get("/v1/positions").await
    }

    /// `GET /v1/logs`. Recent agent activity, newest first.
    pub async fn list_logs(&self, limit: Option<i64>) -> Result<Vec<ActionLog>> {
        match limit {
            Some(n) => self.get(&format!("/v1/logs?limit={n}")).await,
            None => self.get("/v1/logs").await,
        }
    }

    /// `GET /v1/agents/{id}/value-history?range=`. The position's value per
    /// bucket next to what its opening tokens would be worth held. `range` is
    /// `24h`, `7d` (server default), `30d` or `all`.
    pub async fn agent_value_history(
        &self,
        agent_id: &str,
        range: Option<&str>,
    ) -> Result<ValueHistory> {
        self.get(&with_query(
            &format!("/v1/agents/{}/value-history", seg(agent_id)),
            &[("range", range.map(str::to_string))],
        ))
        .await
    }

    /// `GET /v1/agents/{id}/decisions?hours&limit`. Why the agent acted or
    /// held: the server-computed state, what it evaluated and declined, and
    /// which economics basis ran. Raw JSON. `hours` defaults to 24 (1 to 720).
    pub async fn agent_decisions(
        &self,
        agent_id: &str,
        hours: Option<i64>,
        limit: Option<i64>,
    ) -> Result<serde_json::Value> {
        self.get(&with_query(
            &format!("/v1/agents/{}/decisions", seg(agent_id)),
            &[
                ("hours", hours.map(|n| n.to_string())),
                ("limit", limit.map(|n| n.to_string())),
            ],
        ))
        .await
    }

    /// `GET /v1/agents/{id}/public-link`. The agent's live leaderboard link;
    /// 404 when it is not shared.
    pub async fn get_public_link(&self, agent_id: &str) -> Result<PublicLink> {
        self.get(&format!("/v1/agents/{}/public-link", seg(agent_id)))
            .await
    }

    /// `GET /v1/follows`. Slugs of the shared agents this account follows.
    pub async fn list_follows(&self) -> Result<Follows> {
        self.get("/v1/follows").await
    }

    /// `GET /v1/points`. This account's standing in the active season.
    pub async fn points(&self) -> Result<MyPoints> {
        self.get("/v1/points").await
    }

    /// `GET /v1/points/leaderboard?limit&offset`. The season board with this
    /// account's row marked `is_me`.
    pub async fn points_leaderboard(
        &self,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> Result<PointsLeaderboard> {
        self.get(&with_query(
            "/v1/points/leaderboard",
            &[
                ("limit", limit.map(|n| n.to_string())),
                ("offset", offset.map(|n| n.to_string())),
            ],
        ))
        .await
    }

    /// `GET /v1/referral`. Codes, handle, referred count and referral money
    /// (earned, owed and unproven, never summed).
    pub async fn referral(&self) -> Result<Referral> {
        self.get("/v1/referral").await
    }

    /// `GET /v1/referral/creator?days=`. The Creator dashboard by UTC day
    /// (`days` 7 to 90, default 30). 404 for an account without the tier;
    /// claiming a handle grants it.
    pub async fn creator_dashboard(&self, days: Option<i32>) -> Result<CreatorDashboard> {
        self.get(&with_query(
            "/v1/referral/creator",
            &[("days", days.map(|n| n.to_string()))],
        ))
        .await
    }

    /// `GET /v1/referral/handle/check?handle=`. Can this account claim
    /// `/r/<handle>`.
    pub async fn check_handle(&self, handle: &str) -> Result<HandleCheck> {
        self.get(&with_query(
            "/v1/referral/handle/check",
            &[("handle", Some(handle.to_string()))],
        ))
        .await
    }

    /// Any GET this crate does not name, decoded as raw JSON.
    ///
    /// The escape hatch for a field or a route added to the API after this
    /// version. `path` starts with a slash and is appended to the base URL.
    pub async fn get_json(&self, path: &str) -> Result<serde_json::Value> {
        self.get(path).await
    }

    /// `POST` any path on the API, raw JSON in and raw JSON out: the same
    /// escape hatch as [`Client::get_json`], for a route this crate has not
    /// typed yet. `body` of `None` sends `{}`. `timeout` of `None` uses the
    /// read timeout; pass [`Client::fund_timeout`] for a fund-moving route.
    pub async fn post_json(
        &self,
        path: &str,
        body: Option<&serde_json::Value>,
        timeout: Option<Duration>,
    ) -> Result<serde_json::Value> {
        self.post(path, body, timeout.unwrap_or(self.timeout)).await
    }

    /// `GET` any path on the WEB origin ([`Client::web_url`]), raw JSON out:
    /// the escape hatch for the app-served boards. Never carries the API key.
    pub async fn get_web_json(&self, path: &str) -> Result<serde_json::Value> {
        self.get_web(path).await
    }

    // -- agents, write (needs a `trade` key) -------------------------------

    /// `POST /v1/agents`. Create an agent.
    ///
    /// Left unset, [`NewAgent::dry_run`] makes a LIVE agent here; the `/v1`
    /// default is `false`. Set it to `true` to simulate first.
    ///
    /// An agent created here is stamped `origin='api'` and pays the API
    /// performance rate for its whole life, including after autonomous mode is
    /// enabled for it in the app. [`PonkPerks::api_agent_fee`] is that rate.
    pub async fn create_agent(&self, agent: &NewAgent) -> Result<Agent> {
        self.post("/v1/agents", Some(agent), self.timeout).await
    }

    /// `POST /v1/agents/{id}/autonomous`. Turn autonomous signing on or off,
    /// USING a custody mandate the owner already signed in the app.
    ///
    /// A key cannot mint a mandate, and this method sends no grant (the server
    /// answers 422 to a body that carries one). So:
    ///
    /// * `true` works only when the agent has its OWN agent wallet holding an
    ///   active mandate that has not expired and still pays out to this
    ///   account's wallet. Anything else is a 422 whose message says which.
    ///   On success the agent is `managed`, `auto` and live (`dry_run` false).
    ///   Check the returned `status`: an agent a previous exit left `stopped`
    ///   still needs [`resume_agent`].
    /// * `false` is always allowed, so a leaked key can never make the off
    ///   switch harder to reach than the on switch. It turns signing off; it
    ///   does NOT revoke the mandate, which stays on record until it expires
    ///   or is revoked in the app, so a later `true` can re-arm the agent
    ///   while it is unexpired. It closes nothing and moves nothing: funds
    ///   and any open position stay in the agent's wallet.
    ///
    /// The owner is notified either way, and an enable names the API key as
    /// the credential that did it.
    ///
    /// [`resume_agent`]: Client::resume_agent
    pub async fn set_autonomous(&self, agent_id: &str, enabled: bool) -> Result<AutonomousView> {
        self.post(
            &format!("/v1/agents/{}/autonomous", seg(agent_id)),
            Some(&serde_json::json!({ "enabled": enabled })),
            self.timeout,
        )
        .await
    }

    /// `POST /v1/agents/{id}/pause`. Stop the loop.
    ///
    /// The position stays open and keeps earning. Nothing is closed or swept.
    /// On a Perpetuals agent the same call pauses it: it opens nothing new,
    /// and its resting stop and Liquidation Guard keep running.
    pub async fn pause_agent(&self, agent_id: &str) -> Result<Agent> {
        self.post(
            &format!("/v1/agents/{}/pause", seg(agent_id)),
            None::<&()>,
            self.timeout,
        )
        .await
    }

    /// `POST /v1/agents/{id}/resume`. Restart the loop.
    pub async fn resume_agent(&self, agent_id: &str) -> Result<Agent> {
        self.post(
            &format!("/v1/agents/{}/resume", seg(agent_id)),
            None::<&()>,
            self.timeout,
        )
        .await
    }

    /// `POST /v1/agents/{id}/dry-run`. Simulate instead of sending.
    pub async fn set_dry_run(&self, agent_id: &str, dry_run: bool) -> Result<Agent> {
        self.post(
            &format!("/v1/agents/{}/dry-run", seg(agent_id)),
            Some(&serde_json::json!({ "dry_run": dry_run })),
            self.timeout,
        )
        .await
    }

    /// `POST /v1/agents/{id}/mode`. `manual` or `auto`.
    pub async fn set_mode(&self, agent_id: &str, mode: &str) -> Result<Agent> {
        self.post(
            &format!("/v1/agents/{}/mode", seg(agent_id)),
            Some(&serde_json::json!({ "mode": mode })),
            self.timeout,
        )
        .await
    }

    /// `PATCH /v1/agents/{id}/config`. Change how an existing agent recenters
    /// without exiting it.
    ///
    /// `patch` is a flat JSON object: a key with a value sets it, a key set to
    /// `null` clears it back to its default, an absent key is unchanged. On a
    /// bin rebalancer, conservative or volatility-aware agent the keys are
    /// `recenter_mode` (`recenter`, `ping_pong` or `extend`),
    /// `rebalance_direction`, `liquidity_shape`, `ping_pong_bid_bins`,
    /// `ping_pong_ask_bins`, `ping_pong_spread_bins`, `shape_below`,
    /// `shape_above`, `ratio_below_pct`, `rebalance_buffer`, `schedule_secs`,
    /// `cooldown_sec` (60 to 86400) and `max_rebalances_per_day` (1 to 96).
    /// `recenter_mode: "keep_side"` with `keep_side` (`token_x` or `token_y`)
    /// keeps the position one-sided on that token. On Meteora, `reshape`
    /// (`{shape, trigger_bins, buffer_bins?, alternate?}`, trigger 1 to 51)
    /// re-deposits into the same position instead of closing and reopening;
    /// `null` turns it off. Adaptive range recovery takes
    /// `rebalance_cooldown_sec` and `max_rebalances_per_day`. Any other key,
    /// the range width included, is a 422
    /// naming it. Moves no funds; applies to the next recenter.
    ///
    /// ```no_run
    /// # async fn demo(ponk: &ponk::Client, id: &str) -> Result<(), ponk::Error> {
    /// let agent = ponk
    ///     .update_config(id, &serde_json::json!({
    ///         "recenter_mode": "extend",
    ///         "ping_pong_bid_bins": null,
    ///         "ping_pong_ask_bins": null
    ///     }))
    ///     .await?;
    /// # let _ = agent;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn update_config(&self, agent_id: &str, patch: &serde_json::Value) -> Result<Agent> {
        let path = format!("/v1/agents/{}/config", seg(agent_id));
        let request = self.http.patch(self.url(&path)).timeout(self.timeout).json(patch);
        self.send(request, &path, &[]).await
    }

    /// `POST /v1/agents/{id}/exits`. Change an existing agent's exits
    /// (`tp_sl`) and fee handling (`automation`), each a partial patch with
    /// the same null-clears rule as [`Client::update_config`]. A `None` block
    /// is left out of the body and so left unchanged. Moves no funds.
    ///
    /// Besides `stop_loss_pct` and `take_profit_pct`, `tp_sl` takes
    /// `take_profit_market_cap_usd`, `take_profit_position_value_usd` and
    /// `take_profit_value_with_fees_usd`, each a positive USD figure.
    pub async fn update_exits(
        &self,
        agent_id: &str,
        tp_sl: Option<&serde_json::Value>,
        automation: Option<&serde_json::Value>,
    ) -> Result<Agent> {
        self.post(
            &format!("/v1/agents/{}/exits", seg(agent_id)),
            Some(&exits_body(tp_sl, automation)),
            self.timeout,
        )
        .await
    }

    /// `POST /v1/agents/{id}/auto-compound`. Turn auto-compound on or off.
    ///
    /// `min_claimable_base_units` is the pending-fee floor in base units
    /// (`None` sends nothing, which the server reads as 0, the gas dust gate);
    /// `min_claimable_usd` is the dollar floor (`None` leaves it off). Turning
    /// it on while the agent accumulates fees is a 422. Moves no funds.
    pub async fn set_auto_compound(
        &self,
        agent_id: &str,
        auto_compound: bool,
        min_claimable_base_units: Option<u64>,
        min_claimable_usd: Option<f64>,
    ) -> Result<Agent> {
        self.post(
            &format!("/v1/agents/{}/auto-compound", seg(agent_id)),
            Some(&auto_compound_body(
                auto_compound,
                min_claimable_base_units,
                min_claimable_usd,
            )),
            self.timeout,
        )
        .await
    }

    /// `POST /v1/agents/optimize-draft`. Rank settings for a draft agent, the
    /// same answer the app's builder shows. Raw JSON. Needs a `trade` key;
    /// moves no funds and creates nothing.
    pub async fn optimize_draft(&self, draft: &serde_json::Value) -> Result<serde_json::Value> {
        self.post("/v1/agents/optimize-draft", Some(draft), self.timeout)
            .await
    }

    /// `POST /v1/agents/{id}/public-link`. Publish an agent to the
    /// leaderboard, or change the switches on its existing link (idempotent).
    ///
    /// `hide_usd` shares percentages only. `show_onchain` publishes the agent
    /// wallet, position and signatures; `None` keeps what the link has (a new
    /// link starts without it), and it is always off while `hide_usd` is set.
    /// Ponk Clouds agents answer 422 while Clouds is parked.
    pub async fn share_agent(
        &self,
        agent_id: &str,
        hide_usd: bool,
        show_onchain: Option<bool>,
    ) -> Result<PublicLink> {
        self.post(
            &format!("/v1/agents/{}/public-link", seg(agent_id)),
            Some(&share_body(hide_usd, show_onchain)),
            self.timeout,
        )
        .await
    }

    /// `DELETE /v1/agents/{id}/public-link`. Stop sharing. The slug stays dead.
    pub async fn unshare_agent(&self, agent_id: &str) -> Result<LinkRevoked> {
        self.delete(&format!("/v1/agents/{}/public-link", seg(agent_id)))
            .await
    }

    /// `POST /v1/follows/{slug}`. Be told when a shared agent opens,
    /// rebalances or exits. Idempotent; your own agent is a 422.
    pub async fn follow(&self, slug: &str) -> Result<Follow> {
        self.post(&format!("/v1/follows/{}", seg(slug)), None::<&()>, self.timeout)
            .await
    }

    /// `DELETE /v1/follows/{slug}`. Stop following. Idempotent.
    pub async fn unfollow(&self, slug: &str) -> Result<Follow> {
        self.delete(&format!("/v1/follows/{}", seg(slug))).await
    }

    /// `POST /v1/referral/handle`. Claim or change this account's
    /// `/r/<handle>`. The old handle keeps working as a code, and a handle
    /// makes the account a Creator. 409 when someone else owns it.
    pub async fn claim_handle(&self, handle: &str) -> Result<Referral> {
        self.post(
            "/v1/referral/handle",
            Some(&serde_json::json!({ "handle": handle })),
            self.timeout,
        )
        .await
    }

    // -- agents, fund moving (needs a `trade` key) -------------------------

    /// `POST /v1/agents/{id}/compound`. Claim fees and redeposit them now.
    ///
    /// Autonomous agents on Meteora DLMM, Meteora DAMM v2, Orca and Raydium
    /// CLMM; a Ponk Clouds agent is refused (that venue has no fee claim). The
    /// position is read from chain, so the re-deposit cannot be redirected: on
    /// DAMM v2 it goes back into the same pool share.
    ///
    /// # `Ok` is not success
    ///
    /// A refusal at signing time, most commonly an expired custody mandate but
    /// also a risk halt or an exhausted daily cap, is recorded on the action
    /// rather than returned as an error: the call answers 200 and this method
    /// returns `Ok` with a receipt whose `status` is failed, whose `signature`
    /// is `None`, and whose `error_message` says why. So read the receipt.
    ///
    /// ```no_run
    /// # async fn demo(ponk: &ponk::Client, id: &str) -> Result<(), ponk::Error> {
    /// let r = ponk.compound(id).await?;
    /// if r.signature.is_none() {
    ///     // Nothing reached the chain. error_message says why, and
    ///     // risk_failed_checks is populated when the risk engine refused.
    ///     eprintln!("compound did not land: {:?}", r.error_message);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn compound(&self, agent_id: &str) -> Result<ActionReceipt> {
        self.post(
            &format!("/v1/agents/{}/compound", seg(agent_id)),
            None::<&()>,
            self.fund_timeout,
        )
        .await
    }

    /// `POST /v1/agents/{id}/withdraw`. Move SOL out of the agent's wallet.
    ///
    /// Pass `None` to sweep everything spendable. The destination is the
    /// wallet that owns the agent and cannot be named by the request.
    ///
    /// ON AN EVM AGENT this sweeps the idle tokens and the gas coin to the
    /// mandate's proven withdrawal address on the same chain, and only with
    /// no position open: with one open it answers 422 with a sentence that
    /// says to exit. It stops the agent first ([`Client::resume_agent`]
    /// starts it again). `lamports` is ignored there. Read
    /// [`Withdrawal::status`], `sentence`, `amount_wei` and `received`.
    pub async fn withdraw(&self, agent_id: &str, lamports: Option<u64>) -> Result<Withdrawal> {
        let body = match lamports {
            Some(n) => serde_json::json!({ "lamports": n }),
            None => serde_json::json!({}),
        };
        self.post(
            &format!("/v1/agents/{}/withdraw", seg(agent_id)),
            Some(&body),
            self.fund_timeout,
        )
        .await
    }

    /// `POST /v1/agents/{id}/exit`. The full stop.
    ///
    /// Halts the agent, closes its position and sweeps every token plus native
    /// SOL back to the owner's wallet. Idempotent: if a call times out the
    /// work keeps running on the server, and calling again continues it rather
    /// than double-sending.
    pub async fn exit(&self, agent_id: &str) -> Result<Withdrawal> {
        self.post(
            &format!("/v1/agents/{}/exit", seg(agent_id)),
            None::<&()>,
            self.fund_timeout,
        )
        .await
    }

    // -- the agent fleet (0.6.0) ---------------------------------------------

    /// `POST /v1/agents/batch`. Create many agents in one call.
    ///
    /// Each [`NewAgent`] is created on its own through the same handler as
    /// [`Client::create_agent`], so one bad pool refuses only that item. As
    /// there, an unset `dry_run` makes a LIVE agent. `create_wallets` also
    /// makes each agent's own managed wallet, ready for
    /// [`Client::fund_prepare`]; a wallet that could not be made is reported
    /// on its item and never undoes the create. Needs a `trade` key.
    pub async fn create_agents(&self, agents: &[NewAgent], create_wallets: bool) -> Result<FleetBatch> {
        self.post(
            "/v1/agents/batch",
            Some(&serde_json::json!({ "agents": agents, "create_wallets": create_wallets })),
            self.fund_timeout,
        )
        .await
    }

    /// `POST /v1/agents/fund/prepare`. UNSIGNED transfers from your wallet to
    /// each listed agent's own wallet, in as few transactions as fit.
    ///
    /// The request names agent ids, never addresses: the server resolves
    /// every destination under the owner scope. Neither this crate nor the
    /// server signs. Open each of [`FundPlan::sign_urls`] on ponk.exchange
    /// with the wallet connected, or sign `unsigned_tx_b64` in wallet software
    /// you control. A refused plan is `Ok` with `ok == Some(false)` and
    /// `refusal` set. Needs a `trade` key.
    pub async fn fund_prepare(&self, transfers: &[FundRequest]) -> Result<FundPlan> {
        self.post(
            "/v1/agents/fund/prepare",
            Some(&serde_json::json!({ "transfers": transfers })),
            self.timeout,
        )
        .await
    }

    /// `POST /v1/agents/batch/exit` for the listed agents: halt each one,
    /// close its position and sweep its wallet to the owner's own wallet. One
    /// failing does not stop the others. `running` items keep going on the
    /// server; collect them with [`Client::get_batch`]. Needs a `trade` key.
    pub async fn exit_agents(&self, agent_ids: &[&str]) -> Result<FleetBatch> {
        self.post(
            "/v1/agents/batch/exit",
            Some(&serde_json::json!({ "agent_ids": agent_ids })),
            self.fund_timeout,
        )
        .await
    }

    /// `POST /v1/agents/batch/exit` with `all: true`: every agent of this
    /// account that has a managed wallet.
    pub async fn exit_all_agents(&self) -> Result<FleetBatch> {
        self.post(
            "/v1/agents/batch/exit",
            Some(&serde_json::json!({ "all": true })),
            self.fund_timeout,
        )
        .await
    }

    /// `POST /v1/agents/batch/withdraw` for the listed agents: sweep each
    /// wallet's spendable SOL home. The agents keep running.
    pub async fn withdraw_agents(&self, agent_ids: &[&str]) -> Result<FleetBatch> {
        self.post(
            "/v1/agents/batch/withdraw",
            Some(&serde_json::json!({ "agent_ids": agent_ids })),
            self.fund_timeout,
        )
        .await
    }

    /// `POST /v1/agents/batch/withdraw` with `all: true`.
    pub async fn withdraw_all_agents(&self) -> Result<FleetBatch> {
        self.post(
            "/v1/agents/batch/withdraw",
            Some(&serde_json::json!({ "all": true })),
            self.fund_timeout,
        )
        .await
    }

    /// `POST /v1/agents/batch/claim` for the listed agents: each claims its
    /// fees through the same mandate-enforced claim as
    /// [`Client::collect_fees`]. `destination` is `connected` (the default
    /// here: the owner's own wallet) or `agent`. An EVM agent's fees stay in
    /// its agent wallet. An agent that cannot claim is a `skipped` item with
    /// code `nothing_to_collect`; one sent and not confirmed is `unknown`
    /// (`outcome_unknown`): read its state before claiming again. Needs a
    /// `trade` key.
    pub async fn claim_agents(&self, agent_ids: &[&str], destination: Option<&str>) -> Result<FleetBatch> {
        let mut body = serde_json::json!({ "agent_ids": agent_ids });
        if let Some(d) = destination {
            body["destination"] = serde_json::Value::from(d);
        }
        self.post("/v1/agents/batch/claim", Some(&body), self.fund_timeout).await
    }

    /// `POST /v1/agents/batch/claim` with `all: true`: every managed agent of
    /// this account that holds an open position.
    pub async fn claim_all_agents(&self, destination: Option<&str>) -> Result<FleetBatch> {
        let mut body = serde_json::json!({ "all": true });
        if let Some(d) = destination {
            body["destination"] = serde_json::Value::from(d);
        }
        self.post("/v1/agents/batch/claim", Some(&body), self.fund_timeout).await
    }

    /// `GET /v1/agents/batch/{batch_id}`. The latest state of a batch this
    /// account started. Kept for 30 minutes after it finishes.
    pub async fn get_batch(&self, batch_id: &str) -> Result<FleetBatch> {
        self.get(&format!("/v1/agents/batch/{}", seg(batch_id))).await
    }

    /// `GET /v1/agents/fleet?offset&limit`. One page of every agent with its
    /// wallet, mandate and value. `limit` defaults to 25, at most 100.
    pub async fn fleet(&self, offset: Option<usize>, limit: Option<usize>) -> Result<Fleet> {
        self.get(&with_query(
            "/v1/agents/fleet",
            &[
                ("offset", offset.map(|n| n.to_string())),
                ("limit", limit.map(|n| n.to_string())),
            ],
        ))
        .await
    }

    /// Every fleet row, following `next_offset` page by page.
    pub async fn fleet_all(&self, limit: Option<usize>) -> Result<Vec<FleetRow>> {
        let mut rows = Vec::new();
        let mut offset = None;
        loop {
            let page = self.fleet(offset, limit).await?;
            rows.extend(page.rows);
            match page.next_offset {
                Some(next) if Some(next) != offset => offset = Some(next),
                _ => return Ok(rows),
            }
        }
    }

    /// `POST /v1/agents/{id}/wallet`. Create the agent's own managed wallet,
    /// or get the existing one back (`created == Some(false)`). An empty
    /// wallet grants no authority. Needs a `trade` key.
    pub async fn create_agent_wallet(&self, agent_id: &str) -> Result<AgentWalletCreated> {
        self.post(
            &format!("/v1/agents/{}/wallet", seg(agent_id)),
            None::<&()>,
            self.timeout,
        )
        .await
    }

    // -- agents, more actions (0.6.0) ----------------------------------------

    /// `POST /v1/agents/{id}/rebalance`. Close and reopen a managed agent's
    /// range now, signed by the agent's wallet under its mandate. Read the
    /// receipt: a refusal is `Ok` with `signature == None`. Needs a `trade`
    /// key.
    pub async fn rebalance(&self, agent_id: &str, request: &RebalanceRequest) -> Result<RebalanceReceipt> {
        self.post(
            &format!("/v1/agents/{}/rebalance", seg(agent_id)),
            Some(request),
            self.fund_timeout,
        )
        .await
    }

    /// `POST /v1/agents/{id}/collect-fees`. Claim a managed agent's fees.
    /// `destination` is `Some("agent")` (keep them in the agent wallet, the
    /// default) or `Some("connected")` (pay them to the owner's wallet). It
    /// is a choice, not an address. Needs a `trade` key.
    pub async fn collect_fees(&self, agent_id: &str, destination: Option<&str>) -> Result<ActionReceipt> {
        let path = format!("/v1/agents/{}/collect-fees", seg(agent_id));
        match destination {
            Some(d) => {
                self.post(&path, Some(&serde_json::json!({ "destination": d })), self.fund_timeout)
                    .await
            }
            None => self.post(&path, None::<&()>, self.fund_timeout).await,
        }
    }

    /// `GET /v1/agents/{id}/positions`. The agent's positions in the one
    /// shape every chain and venue fills ([`PositionEnvelope`]): value, cost
    /// basis, PnL and yield as [`Observed`] figures, the chain's own ids and
    /// the geometry. Any key scope.
    pub async fn agent_positions(&self, agent_id: &str) -> Result<AgentPositions> {
        self.get(&format!("/v1/agents/{}/positions", seg(agent_id))).await
    }

    /// `POST /v1/agents/{id}/actions/{action}`. One route for every owner
    /// action: `claim`, `compound` or `rebalance`, on Solana and EVM agents
    /// alike. It runs what [`Client::collect_fees`], [`Client::compound`] and
    /// [`Client::rebalance`] run, and refuses an action the venue cannot do
    /// (a compound on Ponk Clouds or PancakeSwap Infinity Bin, a recenter on
    /// a pool share) in one sentence before anything is read from chain.
    /// `body` is the action's own body. Raw JSON answer. Needs a `trade` key.
    pub async fn agent_action(
        &self,
        agent_id: &str,
        action: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value> {
        if !matches!(action, "claim" | "compound" | "rebalance") {
            return Err(Error::InvalidArgument(format!(
                "action must be claim, compound or rebalance, got {action:?}"
            )));
        }
        let path = format!("/v1/agents/{}/actions/{}", seg(agent_id), seg(action));
        self.post(&path, body, self.fund_timeout).await
    }

    /// `PATCH /v1/agents/{id}`. Rename an agent (1 to 100 characters).
    pub async fn rename_agent(&self, agent_id: &str, name: &str) -> Result<Agent> {
        let path = format!("/v1/agents/{}", seg(agent_id));
        let request = self
            .http
            .patch(self.url(&path))
            .timeout(self.timeout)
            .json(&serde_json::json!({ "name": name }));
        self.send(request, &path, &[]).await
    }

    /// `DELETE /v1/agents/{id}`. Delete a finished agent. Refused (409) while
    /// it still holds a position or a balance. A Perpetuals agent is refused
    /// while its Hyperliquid account holds a position or $0.01 or more, a
    /// withdrawal is on its way, or the account cannot be read; a practice
    /// one, or one never authorized, always deletes. Moves no funds.
    pub async fn delete_agent(&self, agent_id: &str) -> Result<()> {
        self.delete::<Option<serde_json::Value>>(&format!("/v1/agents/{}", seg(agent_id)))
            .await
            .map(|_| ())
    }

    /// `GET /v1/agents/{id}/proof?hours=`. What each action cost and earned.
    pub async fn agent_proof(&self, agent_id: &str, hours: Option<i64>) -> Result<AgentProof> {
        self.get(&with_query(
            &format!("/v1/agents/{}/proof", seg(agent_id)),
            &[("hours", hours.map(|n| n.to_string()))],
        ))
        .await
    }

    /// `GET /v1/agents/{id}/range-history?range=`.
    pub async fn agent_range_history(&self, agent_id: &str, range: Option<&str>) -> Result<RangeHistory> {
        self.get(&with_query(
            &format!("/v1/agents/{}/range-history", seg(agent_id)),
            &[("range", range.map(str::to_string))],
        ))
        .await
    }

    // -- the legacy shared wallet (0.6.0) ------------------------------------

    /// `POST /v1/custody/withdraw`. SOL out of the legacy per-user shared
    /// wallet, to the owner's own wallet only. `None` sweeps what is
    /// spendable.
    pub async fn custody_withdraw(&self, lamports: Option<u64>) -> Result<Withdrawal> {
        let body = match lamports {
            Some(n) => serde_json::json!({ "lamports": n }),
            None => serde_json::json!({}),
        };
        self.post("/v1/custody/withdraw", Some(&body), self.fund_timeout).await
    }

    /// `POST /v1/custody/exit`. Exit every managed agent and sweep every
    /// managed wallet, the shared one included, to the owner's own wallet.
    pub async fn custody_exit(&self) -> Result<Withdrawal> {
        self.post("/v1/custody/exit", None::<&()>, self.fund_timeout).await
    }

    // -- account reads (0.6.0) -----------------------------------------------

    /// `GET /v1/portfolio`.
    pub async fn portfolio(&self) -> Result<Portfolio> {
        self.get("/v1/portfolio").await
    }

    /// `GET /v1/portfolio/history?range=` (`24h`, `7d`, `30d`, `90d`, `all`).
    pub async fn portfolio_history(&self, range: Option<&str>) -> Result<PortfolioHistory> {
        self.get(&with_query(
            "/v1/portfolio/history",
            &[("range", range.map(str::to_string))],
        ))
        .await
    }

    /// `GET /v1/transactions?limit=`.
    pub async fn list_transactions(&self, limit: Option<i64>) -> Result<Vec<Transaction>> {
        self.get(&with_query("/v1/transactions", &[("limit", limit.map(|n| n.to_string()))]))
            .await
    }

    /// `GET /v1/risk-events?limit=`.
    pub async fn list_risk_events(&self, limit: Option<i64>) -> Result<Vec<RiskEvent>> {
        self.get(&with_query("/v1/risk-events", &[("limit", limit.map(|n| n.to_string()))]))
            .await
    }

    /// `GET /v1/fees?limit=`.
    pub async fn list_fees(&self, limit: Option<i64>) -> Result<Vec<FeeEvent>> {
        self.get(&with_query("/v1/fees", &[("limit", limit.map(|n| n.to_string()))]))
            .await
    }

    /// `GET /v1/fees/summary`.
    pub async fn fee_summary(&self) -> Result<FeeSummary> {
        self.get("/v1/fees/summary").await
    }

    // -- notifications and recommendations (0.6.0) ---------------------------

    /// `GET /v1/notifications?status&limit`.
    pub async fn list_notifications(&self, status: Option<&str>, limit: Option<i64>) -> Result<Vec<Notification>> {
        self.get(&with_query(
            "/v1/notifications",
            &[
                ("status", status.map(str::to_string)),
                ("limit", limit.map(|n| n.to_string())),
            ],
        ))
        .await
    }

    /// `GET /v1/notifications/unread-count`.
    pub async fn unread_notifications(&self) -> Result<UnreadCount> {
        self.get("/v1/notifications/unread-count").await
    }

    /// `POST /v1/notifications/read-all`.
    pub async fn mark_all_notifications_read(&self) -> Result<ReadAll> {
        self.post("/v1/notifications/read-all", None::<&()>, self.timeout).await
    }

    /// `POST /v1/notifications/{id}/read`.
    pub async fn mark_notification_read(&self, notification_id: &str) -> Result<()> {
        self.post::<(), Option<serde_json::Value>>(
            &format!("/v1/notifications/{}/read", seg(notification_id)),
            None,
            self.timeout,
        )
        .await
        .map(|_| ())
    }

    /// `POST /v1/notifications/{id}/dismiss`.
    pub async fn dismiss_notification(&self, notification_id: &str) -> Result<()> {
        self.post::<(), Option<serde_json::Value>>(
            &format!("/v1/notifications/{}/dismiss", seg(notification_id)),
            None,
            self.timeout,
        )
        .await
        .map(|_| ())
    }

    /// `GET /v1/recommendations?status&limit`.
    pub async fn list_recommendations(&self, status: Option<&str>, limit: Option<i64>) -> Result<Vec<Recommendation>> {
        self.get(&with_query(
            "/v1/recommendations",
            &[
                ("status", status.map(str::to_string)),
                ("limit", limit.map(|n| n.to_string())),
            ],
        ))
        .await
    }

    /// `GET /v1/recommendations/{id}`.
    pub async fn get_recommendation(&self, recommendation_id: &str) -> Result<Recommendation> {
        self.get(&format!("/v1/recommendations/{}", seg(recommendation_id))).await
    }

    /// `POST /v1/recommendations/{id}/review`. Mark it seen.
    pub async fn review_recommendation(&self, recommendation_id: &str) -> Result<Recommendation> {
        self.recommendation_action(recommendation_id, "review").await
    }

    /// `POST /v1/recommendations/{id}/approve`. Flips the status only; it
    /// builds and signs no transaction.
    pub async fn approve_recommendation(&self, recommendation_id: &str) -> Result<Recommendation> {
        self.recommendation_action(recommendation_id, "approve").await
    }

    /// `POST /v1/recommendations/{id}/dismiss`.
    pub async fn dismiss_recommendation(&self, recommendation_id: &str) -> Result<Recommendation> {
        self.recommendation_action(recommendation_id, "dismiss").await
    }

    async fn recommendation_action(&self, recommendation_id: &str, action: &str) -> Result<Recommendation> {
        self.post(
            &format!("/v1/recommendations/{}/{}", seg(recommendation_id), seg(action)),
            None::<&()>,
            self.timeout,
        )
        .await
    }

    /// `POST /v1/recommendations/{id}/snooze`. `None` uses the server default.
    pub async fn snooze_recommendation(&self, recommendation_id: &str, minutes: Option<i64>) -> Result<Recommendation> {
        self.post(
            &format!("/v1/recommendations/{}/snooze", seg(recommendation_id)),
            Some(&serde_json::json!({ "minutes": minutes })),
            self.timeout,
        )
        .await
    }

    // -- settings: notifications and saved presets (0.6.0) -------------------

    /// `GET /v1/notify-settings`.
    pub async fn notify_settings(&self) -> Result<NotifySettings> {
        self.get("/v1/notify-settings").await
    }

    /// `PUT /v1/notify-settings`. Only the switches set to `Some` change.
    pub async fn update_notify_settings(&self, settings: &NotifySettings) -> Result<NotifySettings> {
        let path = "/v1/notify-settings";
        let request = self.http.put(self.url(path)).timeout(self.timeout).json(settings);
        self.send(request, path, &[]).await
    }

    /// `GET /v1/presets`.
    pub async fn list_presets(&self) -> Result<Vec<Preset>> {
        self.get("/v1/presets").await
    }

    /// `POST /v1/presets`. The stored, normalized preset comes back.
    pub async fn create_preset(&self, preset: &NewPreset) -> Result<Preset> {
        self.post("/v1/presets", Some(preset), self.timeout).await
    }

    /// `PUT /v1/presets/{id}`. Replace a preset in place, keeping its id.
    pub async fn update_preset(&self, preset_id: &str, preset: &NewPreset) -> Result<Preset> {
        let path = format!("/v1/presets/{}", seg(preset_id));
        let request = self.http.put(self.url(&path)).timeout(self.timeout).json(preset);
        self.send(request, &path, &[]).await
    }

    /// `DELETE /v1/presets/{id}`.
    pub async fn delete_preset(&self, preset_id: &str) -> Result<()> {
        self.delete::<Option<serde_json::Value>>(&format!("/v1/presets/{}", seg(preset_id)))
            .await
            .map(|_| ())
    }

    // -- swap orders: Jupiter Trigger V2 and Recurring (0.7.0) ---------------
    //
    // Two doors, and neither signs. `plan_orders` returns one link on
    // ponk.exchange where the owner's wallet signs every order (the site's
    // own builders run there). A program that holds its own wallet key uses
    // the self-sign steps: `orders_challenge` and `orders_verify` for a
    // Jupiter session, `craft_order_deposit` for an UNSIGNED deposit, then
    // `create_price_order` / `create_dca_order` with it signed; `cancel_order`
    // for an UNSIGNED withdrawal and `confirm_order_cancel` to land it.
    //
    // The Jupiter access token is an argument of each call, sent as the
    // `X-Jupiter-Session` header and never kept. Every wallet field is the
    // key owner's: the server fills it in and refuses another. Ponk adds no
    // fee to orders.
    //
    // OUTCOME UNKNOWN: create and confirm land a transaction during the
    // request. A 504 with code `outcome_unknown` means it may have landed.
    // Read `list_orders` first and never retry the same create blindly.

    /// `POST /v1/orders/plan`. Validate up to ten orders (and any cancels) and
    /// get the one link where the owner signs them. Nothing is created.
    pub async fn plan_orders(
        &self,
        orders: &[OrderIntent],
        cancel: &[OrderRef],
        cancel_all: bool,
    ) -> Result<OrderPlan> {
        let body = serde_json::json!({ "orders": orders, "cancel": cancel, "cancel_all": cancel_all });
        self.post("/v1/orders/plan", Some(&body), self.timeout).await
    }

    /// `POST /v1/orders/auth/challenge`. `kind` is `message` or `transaction`.
    pub async fn orders_challenge(&self, kind: &str) -> Result<JupiterChallenge> {
        self.post("/v1/orders/auth/challenge", Some(&serde_json::json!({ "type": kind })), self.timeout)
            .await
    }

    /// `POST /v1/orders/auth/verify` with the wallet's base58 signature of a
    /// message challenge.
    pub async fn orders_verify_message(&self, signature: &str) -> Result<JupiterSession> {
        let body = serde_json::json!({ "type": "message", "signature": signature });
        self.post("/v1/orders/auth/verify", Some(&body), self.timeout).await
    }

    /// `POST /v1/orders/auth/verify` with a signed transaction challenge (base64).
    pub async fn orders_verify_transaction(&self, signed_transaction: &str) -> Result<JupiterSession> {
        let body = serde_json::json!({ "type": "transaction", "signedTransaction": signed_transaction });
        self.post("/v1/orders/auth/verify", Some(&body), self.timeout).await
    }

    /// `POST /v1/orders/auth/refresh`.
    pub async fn orders_refresh(&self, refresh_token: &str) -> Result<JupiterSession> {
        let body = serde_json::json!({ "refreshToken": refresh_token });
        self.post("/v1/orders/auth/refresh", Some(&body), self.timeout).await
    }

    /// `POST /v1/orders/auth/logout`.
    pub async fn orders_logout(&self, refresh_token: &str) -> Result<serde_json::Value> {
        let body = serde_json::json!({ "refreshToken": refresh_token });
        self.post("/v1/orders/auth/logout", Some(&body), self.timeout).await
    }

    /// `GET /v1/orders/mint-support?mints=`. Per mint, null when usable in an
    /// order, else the reason Jupiter's deposit would refuse it.
    pub async fn order_mint_support(&self, mints: &[&str]) -> Result<serde_json::Value> {
        self.get(&with_query("/v1/orders/mint-support", &[("mints", Some(mints.join(",")))]))
            .await
    }

    /// `POST /v1/orders/deposit/craft`. The UNSIGNED deposit. `order_type` is
    /// `price` (with `order_sub_type` `single`, `oco` or `otoco`) or `dca`;
    /// `amount` is base units (for DCA, per order times the count).
    pub async fn craft_order_deposit(
        &self,
        jupiter_session: &str,
        input_mint: &str,
        output_mint: &str,
        amount: u64,
        order_type: &str,
        order_sub_type: Option<&str>,
    ) -> Result<DepositCraft> {
        let mut body = serde_json::json!({
            "inputMint": input_mint,
            "outputMint": output_mint,
            "amount": amount.to_string(),
            "orderType": order_type,
        });
        if let Some(sub) = order_sub_type {
            body["orderSubType"] = sub.into();
        }
        self.post_jupiter("/v1/orders/deposit/craft", jupiter_session, Some(&body), self.timeout)
            .await
    }

    /// `POST /v1/orders/price`. Create a limit, trailing, OCO or OTOCO order:
    /// Jupiter's create body with `depositRequestId` and `depositSignedTx`.
    /// Takes the fund timeout. Never retry an `outcome_unknown` blindly.
    pub async fn create_price_order(&self, jupiter_session: &str, body: &serde_json::Value) -> Result<OrderCreated> {
        self.post_jupiter("/v1/orders/price", jupiter_session, Some(body), self.fund_timeout)
            .await
    }

    /// `POST /v1/orders/dca`. Create a DCA plan (`time_based`, or
    /// `price_conditional` with `triggerMint` and a min and/or max USD
    /// price). Takes the fund timeout.
    pub async fn create_dca_order(&self, jupiter_session: &str, body: &serde_json::Value) -> Result<OrderCreated> {
        self.post_jupiter("/v1/orders/dca", jupiter_session, Some(body), self.fund_timeout)
            .await
    }

    /// `POST /v1/orders/{family}/{id}/cancel`. Stop an order and get its
    /// UNSIGNED withdrawal. `family` is `price` or `dca`.
    pub async fn cancel_order(&self, jupiter_session: &str, family: &str, order_id: &str) -> Result<OrderCancel> {
        let path = format!("/v1/orders/{}/{}/cancel", seg(family), seg(order_id));
        self.post_jupiter::<serde_json::Value, _>(&path, jupiter_session, None, self.timeout)
            .await
    }

    /// `POST /v1/orders/{family}/{id}/confirm-cancel`. Land the signed
    /// withdrawal; the funds return to the owner's wallet. Takes the fund timeout.
    pub async fn confirm_order_cancel(
        &self,
        jupiter_session: &str,
        family: &str,
        order_id: &str,
        signed_transaction: &str,
        cancel_request_id: &str,
    ) -> Result<OrderCancel> {
        let path = format!("/v1/orders/{}/{}/confirm-cancel", seg(family), seg(order_id));
        let body = serde_json::json!({ "signedTransaction": signed_transaction, "cancelRequestId": cancel_request_id });
        self.post_jupiter(&path, jupiter_session, Some(&body), self.fund_timeout)
            .await
    }

    /// `GET /v1/orders`. Jupiter's order history as it sent it: one family
    /// (`{"orders": [...]}`), or both as `{"price", "dca"}` when `family` is
    /// `None`. `state` is `active` (open orders) or `past`.
    pub async fn list_orders(
        &self,
        jupiter_session: &str,
        family: Option<&str>,
        state: Option<&str>,
        limit: Option<u32>,
    ) -> Result<serde_json::Value> {
        let path = with_query(
            "/v1/orders",
            &[
                ("family", family.map(str::to_string)),
                ("state", state.map(str::to_string)),
                ("limit", limit.map(|l| l.to_string())),
            ],
        );
        let request = self
            .http
            .get(self.url(&path))
            .timeout(self.timeout)
            .header(JUPITER_SESSION_HEADER, jupiter_session);
        self.send(request, &path, &[]).await
    }

    /// `POST /v1/orders/cancel`. Cancel step one for many orders, or every
    /// open one with `all`. Each item carries its UNSIGNED withdrawal.
    pub async fn cancel_orders(&self, jupiter_session: &str, orders: &[OrderRef], all: bool) -> Result<OrderBatch> {
        let body = serde_json::json!({ "orders": orders, "all": all });
        self.post_jupiter("/v1/orders/cancel", jupiter_session, Some(&body), self.timeout)
            .await
    }

    /// `POST /v1/orders/confirm-cancel`. Land up to ten signed withdrawals;
    /// each item is `{family, id, signedTransaction, cancelRequestId}`.
    /// Takes the fund timeout.
    pub async fn confirm_order_cancels(&self, jupiter_session: &str, items: &[serde_json::Value]) -> Result<OrderBatch> {
        let body = serde_json::json!({ "items": items });
        self.post_jupiter("/v1/orders/confirm-cancel", jupiter_session, Some(&body), self.fund_timeout)
            .await
    }

    // -- copy, live follow and Copy LP (0.7.0) --------------------------------

    /// `POST /v1/agents/{id}/copy-source`. Record that this agent copies a
    /// board agent (`source` is the row's key) and optionally follow it live.
    pub async fn copy_source(
        &self,
        agent_id: &str,
        source: &str,
        follow: bool,
        auto_follow_pool_moves: bool,
    ) -> Result<FollowStatus> {
        let body = serde_json::json!({ "source": source, "follow": follow, "auto_follow_pool_moves": auto_follow_pool_moves });
        self.post(&format!("/v1/agents/{}/copy-source", seg(agent_id)), Some(&body), self.timeout)
            .await
    }

    /// `GET /v1/agents/{id}/follow`.
    pub async fn follow_status(&self, agent_id: &str) -> Result<FollowStatus> {
        self.get(&format!("/v1/agents/{}/follow", seg(agent_id))).await
    }

    /// `POST /v1/agents/{id}/follow`. Follow, live, the agent this copy came
    /// from. Config only, never funds.
    pub async fn follow_leader(&self, agent_id: &str, auto_follow_pool_moves: bool) -> Result<FollowStatus> {
        let body = serde_json::json!({ "auto_follow_pool_moves": auto_follow_pool_moves });
        self.post(&format!("/v1/agents/{}/follow", seg(agent_id)), Some(&body), self.timeout)
            .await
    }

    /// `PATCH /v1/agents/{id}/follow`. `patch` takes `auto_follow_pool_moves`,
    /// `resume_keys` and `pause_keys`.
    pub async fn update_follow(&self, agent_id: &str, patch: &serde_json::Value) -> Result<FollowStatus> {
        let path = format!("/v1/agents/{}/follow", seg(agent_id));
        let request = self.http.patch(self.url(&path)).timeout(self.timeout).json(patch);
        self.send(request, &path, &[]).await
    }

    /// `DELETE /v1/agents/{id}/follow`.
    pub async fn unfollow_leader(&self, agent_id: &str) -> Result<FollowStatus> {
        self.delete(&format!("/v1/agents/{}/follow", seg(agent_id))).await
    }

    /// `POST /v1/agents/{id}/follow/offer`. Accept or decline a leader's pool
    /// move or exit.
    pub async fn answer_follow_offer(&self, agent_id: &str, accept: bool) -> Result<FollowStatus> {
        let body = serde_json::json!({ "accept": accept });
        self.post(&format!("/v1/agents/{}/follow/offer", seg(agent_id)), Some(&body), self.timeout)
            .await
    }

    /// `GET /v1/copy-follows`.
    pub async fn list_copy_follows(&self) -> Result<CopyFollows> {
        self.get("/v1/copy-follows").await
    }

    /// `POST /v1/agents/follow/batch`. Live follow (or unfollow) many copies.
    pub async fn follow_leaders(
        &self,
        agent_ids: &[&str],
        auto_follow_pool_moves: bool,
        unfollow: bool,
    ) -> Result<BatchResult> {
        let items: Vec<serde_json::Value> = agent_ids
            .iter()
            .map(|a| serde_json::json!({ "agent_id": a, "auto_follow_pool_moves": auto_follow_pool_moves }))
            .collect();
        let body = serde_json::json!({ "items": items, "unfollow": unfollow });
        self.post("/v1/agents/follow/batch", Some(&body), self.timeout).await
    }

    /// `POST /v1/follows/batch`. Follow (or unfollow) many shared agents by slug.
    pub async fn follow_many(&self, slugs: &[&str], unfollow: bool) -> Result<BatchResult> {
        let body = serde_json::json!({ "slugs": slugs, "unfollow": unfollow });
        self.post("/v1/follows/batch", Some(&body), self.timeout).await
    }

    /// `GET /v1/agents/{id}/copy-log`.
    pub async fn copy_log(&self, agent_id: &str) -> Result<CopyLog> {
        self.get(&format!("/v1/agents/{}/copy-log", seg(agent_id))).await
    }

    /// `POST /v1/agents/{id}/wallet-follow`. Mirror a wallet's LP moves.
    pub async fn wallet_follow(&self, agent_id: &str, request: &WalletFollowRequest) -> Result<CopyLog> {
        self.post(&format!("/v1/agents/{}/wallet-follow", seg(agent_id)), Some(request), self.timeout)
            .await
    }

    /// `DELETE /v1/agents/{id}/wallet-follow`.
    pub async fn unfollow_wallet(&self, agent_id: &str) -> Result<CopyLog> {
        self.delete(&format!("/v1/agents/{}/wallet-follow", seg(agent_id))).await
    }

    /// `POST /v1/agents/{id}/wallet-follow/offer`.
    pub async fn answer_wallet_offer(&self, agent_id: &str, accept: bool) -> Result<CopyLog> {
        let body = serde_json::json!({ "accept": accept });
        self.post(&format!("/v1/agents/{}/wallet-follow/offer", seg(agent_id)), Some(&body), self.timeout)
            .await
    }

    /// `GET /v1/copy-referral/{key}`.
    pub async fn copy_referral(&self, key: &str) -> Result<CopyReferralOffer> {
        self.get(&format!("/v1/copy-referral/{}", seg(key))).await
    }

    /// `POST /v1/copy-referral/{key}`.
    pub async fn attach_copy_referral(&self, key: &str) -> Result<CopyReferralAttach> {
        self.post::<serde_json::Value, _>(&format!("/v1/copy-referral/{}", seg(key)), None, self.timeout)
            .await
    }

    // -- the self-custody loop: prepare, sign in your wallet, mark (0.7.0) ----
    //
    // Every prepare returns UNSIGNED transactions for the key owner's own
    // wallet. Sign in wallet software you control, send, then report the
    // signature with the matching mark call. Bodies are the session routes'
    // own, passed through as JSON.

    /// `POST /v1/agents/{id}/rebalance/prepare`.
    pub async fn agent_rebalance_prepare(&self, agent_id: &str, body: &serde_json::Value) -> Result<Prepared> {
        self.post(&format!("/v1/agents/{}/rebalance/prepare", seg(agent_id)), Some(body), self.timeout)
            .await
    }

    /// `POST /v1/agents/{id}/rebalance/prepare-split[?simulate=true]`.
    pub async fn agent_rebalance_prepare_split(
        &self,
        agent_id: &str,
        body: &serde_json::Value,
        simulate: bool,
    ) -> Result<Prepared> {
        let mut path = format!("/v1/agents/{}/rebalance/prepare-split", seg(agent_id));
        if simulate {
            path.push_str("?simulate=true");
        }
        self.post(&path, Some(body), self.timeout).await
    }

    /// `POST /v1/agents/{id}/rebalance/prepare-open`. The open leg; sign `open_tx_b64`.
    pub async fn agent_rebalance_prepare_open(&self, agent_id: &str, body: &serde_json::Value) -> Result<Prepared> {
        self.post(&format!("/v1/agents/{}/rebalance/prepare-open", seg(agent_id)), Some(body), self.timeout)
            .await
    }

    /// `POST /v1/agents/{id}/rebalance/mark-signature`.
    pub async fn agent_rebalance_mark(&self, agent_id: &str, body: &serde_json::Value) -> Result<MarkedTx> {
        self.post(&format!("/v1/agents/{}/rebalance/mark-signature", seg(agent_id)), Some(body), self.timeout)
            .await
    }

    /// `POST /v1/agents/{id}/collect-fees/prepare`.
    pub async fn agent_fees_prepare(&self, agent_id: &str) -> Result<Prepared> {
        self.post::<serde_json::Value, _>(&format!("/v1/agents/{}/collect-fees/prepare", seg(agent_id)), None, self.timeout)
            .await
    }

    /// `POST /v1/agents/{id}/collect-fees/mark-signature`.
    pub async fn agent_fees_mark(&self, agent_id: &str, draft_event_ids: &[&str], signature: &str) -> Result<MarkedTx> {
        let body = serde_json::json!({ "draft_event_ids": draft_event_ids, "signature": signature });
        self.post(&format!("/v1/agents/{}/collect-fees/mark-signature", seg(agent_id)), Some(&body), self.timeout)
            .await
    }

    /// `POST /v1/agents/{id}/collect-fees/confirm`.
    pub async fn agent_fees_confirm(&self, agent_id: &str, signature: &str, fee_token_mints: &[&str]) -> Result<MarkedTx> {
        let body = serde_json::json!({ "signature": signature, "fee_token_mints": fee_token_mints });
        self.post(&format!("/v1/agents/{}/collect-fees/confirm", seg(agent_id)), Some(&body), self.timeout)
            .await
    }

    /// `POST /v1/positions/open/prepare`.
    pub async fn position_open_prepare(&self, body: &serde_json::Value) -> Result<Prepared> {
        self.post("/v1/positions/open/prepare", Some(body), self.timeout).await
    }

    /// `POST /v1/positions/mark-tx`.
    pub async fn position_mark_tx(&self, body: &serde_json::Value) -> Result<MarkedTx> {
        self.post("/v1/positions/mark-tx", Some(body), self.timeout).await
    }

    /// `POST /v1/positions/{position}/rebalance/prepare-split`.
    pub async fn position_rebalance_split(&self, position: &str, body: &serde_json::Value) -> Result<Prepared> {
        self.post(&format!("/v1/positions/{}/rebalance/prepare-split", seg(position)), Some(body), self.timeout)
            .await
    }

    /// `POST /v1/positions/{position}/rebalance/prepare-open`.
    pub async fn position_rebalance_open(&self, position: &str, body: &serde_json::Value) -> Result<Prepared> {
        self.post(&format!("/v1/positions/{}/rebalance/prepare-open", seg(position)), Some(body), self.timeout)
            .await
    }

    /// `POST /v1/positions/{position}/rebalance/prepare`. Orca or Raydium recenter.
    pub async fn position_rebalance_tick(&self, position: &str, body: &serde_json::Value) -> Result<Prepared> {
        self.post(&format!("/v1/positions/{}/rebalance/prepare", seg(position)), Some(body), self.timeout)
            .await
    }

    /// `POST /v1/positions/{position}/compound/prepare`.
    pub async fn position_compound_prepare(&self, position: &str) -> Result<Prepared> {
        self.post::<serde_json::Value, _>(&format!("/v1/positions/{}/compound/prepare", seg(position)), None, self.timeout)
            .await
    }

    /// `POST /v1/positions/{position}/claim-fees/prepare`.
    pub async fn position_claim_prepare(&self, position: &str) -> Result<Prepared> {
        self.post::<serde_json::Value, _>(&format!("/v1/positions/{}/claim-fees/prepare", seg(position)), None, self.timeout)
            .await
    }

    /// `POST /v1/lp/{dex}/withdraw/prepare`. `dex` is `meteora_dlmm`,
    /// `meteora_damm_v2`, `orca`, `raydium` or `ponk_clouds`; `bps_to_remove`
    /// 1 to 10000. The owner is the key's wallet.
    ///
    /// On `meteora_damm_v2` the closing 100% claims the fees first (and so
    /// carries Ponk's fee on them), a partial withdraw collects no fees, and
    /// [`Prepared::closes_position`] says whether the position is also closed.
    pub async fn lp_withdraw_prepare(
        &self,
        dex: &str,
        pool_address: &str,
        position: &str,
        bps_to_remove: u16,
    ) -> Result<Prepared> {
        let body = serde_json::json!({ "pool_address": pool_address, "position": position, "bps_to_remove": bps_to_remove });
        self.post(&format!("/v1/lp/{}/withdraw/prepare", seg(dex)), Some(&body), self.timeout)
            .await
    }

    // -- self-custody builders for any wallet, no key needed --------------
    //
    // The `/public/lp/{dex}/...` routes build an UNSIGNED transaction for the
    // `owner` named, simulated before it is returned. Nothing is signed or
    // sent. Echo any `fee_event_ids` to `position_mark_tx` with the signature
    // once it lands.

    /// `POST /public/lp/{dex}/withdraw/prepare`. Withdraw from `owner`'s
    /// position. `dex` is `meteora_damm_v2`, `orca`, `raydium` or
    /// `ponk_clouds` (Meteora DLMM withdraws through
    /// [`Client::lp_withdraw_prepare`] with a key); `bps_to_remove` 1 to 10000.
    pub async fn lp_withdraw_prepare_public(
        &self,
        dex: &str,
        pool_address: &str,
        position: &str,
        owner: &str,
        bps_to_remove: u16,
    ) -> Result<Prepared> {
        let body = serde_json::json!({
            "pool_address": pool_address,
            "position": position,
            "owner": owner,
            "bps_to_remove": bps_to_remove,
        });
        self.post(&format!("/public/lp/{}/withdraw/prepare", seg(dex)), Some(&body), self.timeout)
            .await
    }

    /// `POST /public/lp/{dex}/add-liquidity/prepare`. Add to `owner`'s
    /// existing position. `dex` is `meteora_damm_v2`, `orca` or `raydium`.
    /// Amounts are base units, sent as strings so a u64 survives JSON; on
    /// `meteora_damm_v2` they are ceilings the pool's curve takes in its own
    /// ratio.
    pub async fn lp_add_liquidity_prepare(
        &self,
        dex: &str,
        pool_address: &str,
        position: &str,
        owner: &str,
        amount_x: u64,
        amount_y: u64,
    ) -> Result<Prepared> {
        let body = serde_json::json!({
            "pool_address": pool_address,
            "position": position,
            "owner": owner,
            "amount_x": amount_x.to_string(),
            "amount_y": amount_y.to_string(),
        });
        self.post(&format!("/public/lp/{}/add-liquidity/prepare", seg(dex)), Some(&body), self.timeout)
            .await
    }

    /// `POST /public/lp/meteora_damm_v2/open/prepare`. Open a Meteora DAMM v2
    /// position for `owner`.
    ///
    /// A DAMM v2 position is a share of the pool with NO price range, so it
    /// opens with two amounts and nothing else. Amounts are base units (sent
    /// as strings), ceilings the pool's curve takes in its own ratio; both
    /// zero is refused. `max_slippage_bps` defaults to 100 on the server and
    /// is clamped to 1..1000. The transaction is already partially signed by
    /// the fresh position-NFT mint it creates; [`Prepared::position_address`]
    /// and [`Prepared::position_nft_mint`] name the new position.
    pub async fn damm_v2_open_prepare(
        &self,
        pool_address: &str,
        owner: &str,
        amount_x: u64,
        amount_y: u64,
        max_slippage_bps: Option<u16>,
    ) -> Result<Prepared> {
        let mut body = serde_json::json!({
            "pool_address": pool_address,
            "owner": owner,
            "amount_x": amount_x.to_string(),
            "amount_y": amount_y.to_string(),
        });
        if let Some(bps) = max_slippage_bps {
            body["max_slippage_bps"] = serde_json::json!(bps);
        }
        self.post("/public/lp/meteora_damm_v2/open/prepare", Some(&body), self.timeout)
            .await
    }

    /// `POST /public/lp/meteora_damm_v2/claim/prepare`. Claim a DAMM v2
    /// position's fees, with Ponk's fee on them in the same transaction:
    /// [`Prepared::fee`] is the per-leg review and `fee_event_ids` the drafts
    /// to echo to [`Client::position_mark_tx`]. Nothing to claim answers 400.
    pub async fn damm_v2_claim_prepare(&self, pool_address: &str, position: &str, owner: &str) -> Result<Prepared> {
        let body = serde_json::json!({ "pool_address": pool_address, "position": position, "owner": owner });
        self.post("/public/lp/meteora_damm_v2/claim/prepare", Some(&body), self.timeout)
            .await
    }

    /// `POST /v1/wallet/reclaim-wsol/prepare`.
    pub async fn reclaim_wsol_prepare(&self) -> Result<Prepared> {
        self.post::<serde_json::Value, _>("/v1/wallet/reclaim-wsol/prepare", None, self.timeout)
            .await
    }

    /// `GET /v1/wallet/stranded-positions`.
    pub async fn stranded_positions(&self) -> Result<StrandedPositions> {
        self.get("/v1/wallet/stranded-positions").await
    }

    /// `POST /v1/wallet/cleanup-position/prepare`.
    pub async fn cleanup_position_prepare(&self, position_address: &str) -> Result<Prepared> {
        let body = serde_json::json!({ "position_address": position_address });
        self.post("/v1/wallet/cleanup-position/prepare", Some(&body), self.timeout)
            .await
    }

    /// `POST /v1/positions/sync`. `filter` may name `pool_address`,
    /// `position_address` and `dex`.
    pub async fn positions_sync(&self, filter: &serde_json::Value) -> Result<Vec<Position>> {
        self.post("/v1/positions/sync", Some(filter), self.timeout).await
    }

    /// `POST /v1/positions/share-telegram`. Post a PnL card to the linked Telegram.
    pub async fn share_position_telegram(&self, card: &serde_json::Value) -> Result<TelegramShared> {
        self.post("/v1/positions/share-telegram", Some(card), self.timeout).await
    }

    /// `GET /v1/clouds/referrals`.
    pub async fn clouds_referrals(&self) -> Result<serde_json::Value> {
        self.get("/v1/clouds/referrals").await
    }

    /// `POST /v1/clouds/referrals/claim/prepare`. One pool's accrual, unsigned.
    pub async fn clouds_referral_claim_prepare(&self, pool: &str) -> Result<Prepared> {
        let body = serde_json::json!({ "pool": pool });
        self.post("/v1/clouds/referrals/claim/prepare", Some(&body), self.timeout)
            .await
    }

    // -- account: calls, push, cards, referral, privacy, logs (0.7.0) --------

    /// `GET /v1/calls/preview?mint=`. What a call on this token would attach.
    /// `mint` is a Solana mint, an EVM token id (`eip155:<chain id>:0x...`)
    /// or an EVM pool id; a pool resolves to its token (the side that is not
    /// the gas coin or a stable) and the answer's `mint` is that token's id.
    /// The answer carries `chain` and, on an EVM token, `price_source`.
    pub async fn call_preview(&self, mint: &str) -> Result<CallPreview> {
        self.get(&with_query("/v1/calls/preview", &[("mint", Some(mint.to_string()))]))
            .await
    }

    /// `POST /v1/calls`. The server reads your position from chain itself.
    /// `mint` takes the same three forms as [`Client::call_preview`]. A call
    /// on an EVM token is posted by hand (`auto` is false) and its Holder
    /// mark is your own EVM agents whose pool holds the token. A gas coin or
    /// a dollar stable is refused (400). Needs a `trade` key.
    pub async fn post_call(&self, mint: &str, text: &str) -> Result<Call> {
        let body = serde_json::json!({ "mint": mint, "text": text });
        self.post("/v1/calls", Some(&body), self.timeout).await
    }

    /// `DELETE /v1/calls/{id}`.
    pub async fn delete_call(&self, call_id: &str) -> Result<serde_json::Value> {
        self.delete(&format!("/v1/calls/{}", seg(call_id))).await
    }

    /// `GET /v1/push[?endpoint=]`.
    pub async fn push_settings(&self, endpoint: Option<&str>) -> Result<PushSettings> {
        self.get(&with_query("/v1/push", &[("endpoint", endpoint.map(str::to_string))]))
            .await
    }

    /// `PUT /v1/push/prefs`. Only the keys in `prefs` change.
    pub async fn set_push_prefs(&self, prefs: &serde_json::Value) -> Result<serde_json::Value> {
        self.put_json("/v1/push/prefs", prefs).await
    }

    /// `POST /v1/push/subscriptions`. A browser push service endpoint only.
    pub async fn push_subscribe(&self, endpoint: &str, p256dh: &str, auth: &str) -> Result<()> {
        let body = serde_json::json!({ "endpoint": endpoint, "keys": { "p256dh": p256dh, "auth": auth } });
        self.post::<_, Option<serde_json::Value>>("/v1/push/subscriptions", Some(&body), self.timeout)
            .await
            .map(|_| ())
    }

    /// `DELETE /v1/push/subscriptions`.
    pub async fn push_unsubscribe(&self, endpoint: &str) -> Result<()> {
        let path = "/v1/push/subscriptions";
        let body = serde_json::json!({ "endpoint": endpoint });
        let request = self.http.delete(self.url(path)).timeout(self.timeout).json(&body);
        self.send::<Option<serde_json::Value>>(request, path, &[]).await.map(|_| ())
    }

    /// `POST /v1/push/test`. Once a minute.
    pub async fn push_test(&self) -> Result<PushTest> {
        self.post::<serde_json::Value, _>("/v1/push/test", None, self.timeout).await
    }

    /// `GET /v1/pnl-card`.
    pub async fn pnl_card(&self) -> Result<CardLook> {
        self.get("/v1/pnl-card").await
    }

    /// `PUT /v1/pnl-card`.
    pub async fn set_pnl_card(&self, prefs: &serde_json::Value) -> Result<CardLook> {
        self.put_json("/v1/pnl-card", prefs).await
    }

    /// `GET /v1/referral-card`.
    pub async fn referral_card(&self) -> Result<CardLook> {
        self.get("/v1/referral-card").await
    }

    /// `PUT /v1/referral-card`.
    pub async fn set_referral_card(&self, prefs: &serde_json::Value) -> Result<CardLook> {
        self.put_json("/v1/referral-card", prefs).await
    }

    /// `POST /v1/referral/code`. Claim the code this account was referred by.
    pub async fn set_referral_code(&self, code: &str) -> Result<Referral> {
        self.post("/v1/referral/code", Some(&serde_json::json!({ "code": code })), self.timeout)
            .await
    }

    /// `POST /v1/referral/codes`.
    pub async fn add_referral_code(&self, code: &str, label: Option<&str>) -> Result<Referral> {
        let body = serde_json::json!({ "code": code, "label": label });
        self.post("/v1/referral/codes", Some(&body), self.timeout).await
    }

    /// `POST /v1/referral/creator/apply`.
    pub async fn apply_creator(&self, handle: Option<&str>, note: Option<&str>) -> Result<Referral> {
        let body = serde_json::json!({ "handle": handle, "note": note });
        self.post("/v1/referral/creator/apply", Some(&body), self.timeout).await
    }

    /// `GET /v1/leaderboard-privacy`.
    pub async fn leaderboard_privacy(&self) -> Result<LeaderboardPrivacy> {
        self.get("/v1/leaderboard-privacy").await
    }

    /// `PUT /v1/leaderboard-privacy`.
    pub async fn set_leaderboard_privacy(&self, request: &PrivacyRequest) -> Result<LeaderboardPrivacy> {
        self.put_json("/v1/leaderboard-privacy", request).await
    }

    /// `GET /v1/agents/{id}/leaderboard-visibility`.
    pub async fn agent_visibility(&self, agent_id: &str) -> Result<AgentVisibility> {
        self.get(&format!("/v1/agents/{}/leaderboard-visibility", seg(agent_id))).await
    }

    /// `PUT /v1/agents/{id}/leaderboard-visibility`.
    pub async fn set_agent_visibility(&self, agent_id: &str, hidden: bool) -> Result<AgentVisibility> {
        self.put_json(
            &format!("/v1/agents/{}/leaderboard-visibility", seg(agent_id)),
            &serde_json::json!({ "hidden": hidden }),
        )
        .await
    }

    /// `DELETE /v1/logs`. Hides the log up to now; the fund ledger is never deleted.
    pub async fn clear_logs(&self) -> Result<LogsCleared> {
        self.delete("/v1/logs").await
    }

    /// `GET /v1/recap/weekly`. Kept as JSON; [`Client::weekly_recap_typed`]
    /// decodes the same body.
    pub async fn weekly_recap(&self) -> Result<serde_json::Value> {
        self.get("/v1/recap/weekly").await
    }

    /// `GET /v1/recap/weekly`, typed: the week's agents, summed P&L and fees,
    /// the best agent with its `chain`, and your rank in the week's race
    /// across every chain.
    pub async fn weekly_recap_typed(&self) -> Result<WeeklyRecap> {
        self.get("/v1/recap/weekly").await
    }

    /// `GET /v1/feed-prefs`. The account's saved chain filter: one choice per
    /// account, used by every signed-in board and tracker read that names no
    /// chains. A `read` key is enough.
    pub async fn feed_prefs(&self) -> Result<FeedPrefs> {
        self.get("/v1/feed-prefs").await
    }

    /// `PATCH /v1/feed-prefs`. Save the chain filter: [`FeedChains::All`]
    /// (sent as `"all"`) or [`FeedChains::Only`] with chain ids (an empty
    /// list is every chain; `bnb` is sent as `bsc`). An unknown id is
    /// [`Error::InvalidArgument`] before a request. Needs a `trade` key.
    pub async fn set_feed_prefs(&self, chains: &FeedChains) -> Result<FeedPrefs> {
        let body = match chains {
            FeedChains::All => FeedChains::All,
            FeedChains::Only(ids) => {
                let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
                match chain_ids(&refs)? {
                    Some(list) => FeedChains::Only(list),
                    None => FeedChains::All,
                }
            }
        };
        self.patch_json("/v1/feed-prefs", &serde_json::json!({ "chains": body })).await
    }

    /// `GET /v1/ponkillionaires`. Your standing in this week's race.
    pub async fn my_ponkillionaires(&self) -> Result<serde_json::Value> {
        self.get("/v1/ponkillionaires").await
    }

    /// `GET /v1/telegram`. Linking itself is done in the app.
    pub async fn telegram_status(&self) -> Result<TelegramStatus> {
        self.get("/v1/telegram").await
    }

    /// `POST /v1/presets/rank`. Every wizard preset and your saved models,
    /// replayed by the site's Plot engine on one pool's window and ranked.
    /// Six a minute per account; a repeat is cached.
    pub async fn rank_presets(&self, request: &RankRequest) -> Result<PresetRank> {
        self.post("/v1/presets/rank", Some(request), self.timeout).await
    }

    // -- people and the social graph (0.10.0) --------------------------------

    /// `GET /public/people/{key}`. A public profile.
    ///
    /// `key` is an @handle (with or without the @), any /r/ referral code, a
    /// shown wallet, or a `t-<owner_key>` tag. A private account answers with
    /// its handle, bio, X and picture only. 404 for a key that names nothing
    /// public. No key needed.
    pub async fn profile(&self, key: &str) -> Result<Profile> {
        self.get(&format!("/public/people/{}", seg(key.trim_start_matches('@'))))
            .await
    }

    /// `GET /public/people/{key}/followers`. Who follows this person. Private
    /// followers are counted, never named. Page with `next_cursor`.
    pub async fn followers(&self, key: &str, cursor: Option<&str>) -> Result<PeopleList> {
        self.get(&with_query(
            &format!("/public/people/{}/followers", seg(key.trim_start_matches('@'))),
            &[("cursor", cursor.map(str::to_string))],
        ))
        .await
    }

    /// `GET /public/people/{key}/following`. Who this person follows.
    pub async fn following(&self, key: &str, cursor: Option<&str>) -> Result<PeopleList> {
        self.get(&with_query(
            &format!("/public/people/{}/following", seg(key.trim_start_matches('@'))),
            &[("cursor", cursor.map(str::to_string))],
        ))
        .await
    }

    /// `GET /public/people/{key}/activity`. One person's agent, LP, call and
    /// (when they share them) swap activity, newest first.
    ///
    /// `kinds` is `all`, `agents`, `lp`, `swaps` or `calls`; `pnl_only` keeps
    /// closes and exits with a PnL.
    pub async fn person_activity(
        &self,
        key: &str,
        cursor: Option<&str>,
        kinds: Option<&str>,
        pnl_only: bool,
    ) -> Result<SocialFeed> {
        self.get(&with_query(
            &format!("/public/people/{}/activity", seg(key.trim_start_matches('@'))),
            &[
                ("cursor", cursor.map(str::to_string)),
                ("kinds", kinds.map(str::to_string)),
                ("pnl", pnl_only.then(|| "true".to_string())),
            ],
        ))
        .await
    }

    /// `GET /public/people/{key}/positions`. A person's open positions on
    /// Meteora, Orca and Raydium, each with its Copy action.
    pub async fn person_positions(&self, key: &str) -> Result<PersonPositions> {
        self.get(&format!("/public/people/{}/positions", seg(key.trim_start_matches('@'))))
            .await
    }

    /// `GET /public/people-search?q=&cursor=`. Ponk accounts by @handle (the @
    /// is optional), creator handle, /r/ code or display name, from the first
    /// letter, case-insensitive. Twenty a page: pass `next_cursor` back as
    /// `cursor`. No key needed.
    pub async fn people_search(&self, q: &str, cursor: Option<&str>) -> Result<PeopleSearch> {
        self.get(&with_query(
            "/public/people-search",
            &[("q", Some(q.to_string())), ("cursor", cursor.map(str::to_string))],
        ))
        .await
    }

    /// `GET /public/social/recommended?limit=`. Who to follow, with the reason
    /// for each, for a reader with no account. `limit` is 1 to 30 (default
    /// 10). [`my_recommended`] is the same for your own account.
    ///
    /// [`my_recommended`]: Client::my_recommended
    pub async fn recommended_people(&self, limit: Option<i64>) -> Result<Recommendations> {
        self.get(&with_query(
            "/public/social/recommended",
            &[("limit", limit.map(|n| n.to_string()))],
        ))
        .await
    }

    /// `GET /public/people/{key}/similar?limit=`. Traders like this one: the
    /// same pools in the last 30 days, and the people this person's followers
    /// also follow. Never the person themself.
    pub async fn similar_people(&self, key: &str, limit: Option<i64>) -> Result<Recommendations> {
        self.get(&with_query(
            &format!("/public/people/{}/similar", seg(key.trim_start_matches('@'))),
            &[("limit", limit.map(|n| n.to_string()))],
        ))
        .await
    }

    /// `GET /public/people-leaderboard`. Ponk accounts ranked over `window`
    /// (`24h`, `7d`, `30d`) by PnL, with ROI and vs HODL beside it.
    pub async fn people_board(
        &self,
        window: Option<&str>,
        sort: Option<&str>,
        limit: Option<i64>,
    ) -> Result<PeopleBoard> {
        self.get(&with_query(
            "/public/people-leaderboard",
            &[
                ("window", window.map(str::to_string)),
                ("sort", sort.map(str::to_string)),
                ("limit", limit.map(|n| n.to_string())),
            ],
        ))
        .await
    }

    /// `GET /public/social/feed`. Activity of every public account, newest
    /// first (the signed-out Following tab).
    pub async fn live_feed(
        &self,
        cursor: Option<&str>,
        kinds: Option<&str>,
        pnl_only: bool,
    ) -> Result<SocialFeed> {
        self.get(&with_query(
            "/public/social/feed",
            &[
                ("cursor", cursor.map(str::to_string)),
                ("kinds", kinds.map(str::to_string)),
                ("pnl", pnl_only.then(|| "true".to_string())),
            ],
        ))
        .await
    }

    /// `POST /v1/people/{key}/follow`. Follow a person: their agent, LP, call
    /// and shared swap activity lands in your Following feed. Idempotent. Needs
    /// a `trade` key.
    pub async fn follow_person(&self, key: &str) -> Result<FollowState> {
        self.post(
            &format!("/v1/people/{}/follow", seg(key.trim_start_matches('@'))),
            None::<&()>,
            self.timeout,
        )
        .await
    }

    /// `DELETE /v1/people/{key}/follow`. Stop following. Idempotent. Needs a
    /// `trade` key.
    pub async fn unfollow_person(&self, key: &str) -> Result<FollowState> {
        self.delete(&format!("/v1/people/{}/follow", seg(key.trim_start_matches('@'))))
            .await
    }

    /// `GET /v1/social/recommended?limit=`. Who to follow, for your account:
    /// also ranked by who the people you follow follow, leaving out who you
    /// already follow or dismissed.
    pub async fn my_recommended(&self, limit: Option<i64>) -> Result<Recommendations> {
        self.get(&with_query(
            "/v1/social/recommended",
            &[("limit", limit.map(|n| n.to_string()))],
        ))
        .await
    }

    /// `POST /v1/social/recommended/{key}/dismiss`. Never suggest this person
    /// again. Answers `{"key", "dismissed": true}`. Needs a `trade` key.
    pub async fn dismiss_recommended(&self, key: &str) -> Result<serde_json::Value> {
        self.post(
            &format!("/v1/social/recommended/{}/dismiss", seg(key.trim_start_matches('@'))),
            None::<&()>,
            self.timeout,
        )
        .await
    }

    /// `GET /v1/me/following`. Everyone you follow, private accounts included,
    /// plus the shared agents you follow one by one.
    pub async fn my_following(&self) -> Result<MyFollowing> {
        self.get("/v1/me/following").await
    }

    /// `GET /v1/social/feed`. Your Following feed, newest first. `kinds` is
    /// `all`, `agents`, `lp`, `swaps` or `calls`; `pnl_only` keeps closes and
    /// exits with a PnL. Page with `next_cursor`.
    pub async fn following_feed(
        &self,
        cursor: Option<&str>,
        kinds: Option<&str>,
        pnl_only: bool,
    ) -> Result<SocialFeed> {
        self.get(&with_query(
            "/v1/social/feed",
            &[
                ("cursor", cursor.map(str::to_string)),
                ("kinds", kinds.map(str::to_string)),
                ("pnl", pnl_only.then(|| "true".to_string())),
            ],
        ))
        .await
    }

    /// Stream social activity over Server-Sent Events, indefinitely.
    ///
    /// `GET /public/social/stream` (`public = true`, no key) or
    /// `GET /me/social/stream` (`public = false`, your following graph, needs
    /// a key). The returned [`SocialStream`] yields one [`StreamEvent`] per
    /// frame from [`SocialStream::next_event`]: one `ready` on connect, a `row`
    /// for each event as it happens, and a `resync` when the server wants the
    /// client to reload from [`live_feed`]. The 15s keep-alive comment is
    /// skipped.
    ///
    /// The API exposes no WebSocket: Server-Sent Events are the transport, and
    /// this is a one-way read. The request carries no timeout, so it stays open
    /// until the server closes it or the connection drops; reconnection is the
    /// caller's, and after a `resync` read [`live_feed`] to fill the gap before
    /// streaming again.
    ///
    /// [`live_feed`]: Client::live_feed
    pub async fn stream_social(&self, public: bool) -> Result<SocialStream> {
        let path = if public {
            "/public/social/stream"
        } else {
            "/me/social/stream"
        };
        let mut request = self
            .http
            .get(self.url(path))
            .header(reqwest::header::ACCEPT, "text/event-stream");
        if public {
            // The public stream is anonymous: no key is sent even when the
            // client holds one.
        } else {
            match &self.api_key {
                Some(key) => request = request.bearer_auth(key),
                None => {
                    return Err(Error::Api(ApiError {
                        status: 401,
                        code: "no_api_key".to_string(),
                        message: "stream_social(public = false) needs an API key: construct the \
                                  client with one. Nothing was sent."
                            .to_string(),
                        request_id: None,
                        body: None,
                    }))
                }
            }
        }
        let response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await?;
            return Err(Error::Api(ApiError::from_body(status.as_u16(), Some(body))));
        }
        Ok(SocialStream::new(response))
    }

    // -- calls, X account cards and wallet PnL (0.10.0) ----------------------

    /// `GET /public/calls/{id}`. One call with its outcome so far. Public.
    pub async fn call(&self, call_id: &str) -> Result<serde_json::Value> {
        self.get(&format!("/public/calls/{}", seg(call_id))).await
    }

    /// `GET /public/x/account/{handle}`. One X account's caller card: calls,
    /// multiples, hit rate, 2x rate, first calls, rank and recent calls over
    /// `days` (default 30). Public.
    pub async fn x_account(&self, handle: &str, days: Option<i64>) -> Result<XAccountCard> {
        self.get(&with_query(
            &format!("/public/x/account/{}", seg(handle.trim_start_matches('@'))),
            &[("days", days.map(|n| n.to_string()))],
        ))
        .await
    }

    /// `GET /public/calls/top`. The best calls of the last `days` (default 7,
    /// up to 90), ranked by their multiple since the call. `source` is `ponk`
    /// (default), `x` or `all`. Public.
    pub async fn top_calls(
        &self,
        days: Option<i64>,
        limit: Option<i64>,
        source: Option<&str>,
    ) -> Result<TopCalls> {
        self.get(&with_query(
            "/public/calls/top",
            &[
                ("days", days.map(|n| n.to_string())),
                ("limit", limit.map(|n| n.to_string())),
                ("source", source.map(str::to_string)),
            ],
        ))
        .await
    }

    /// [`Client::top_calls`] on tokens on `chains` only (chain ids, or
    /// `["all"]`; `None` is every chain).
    pub async fn top_calls_on(
        &self,
        days: Option<i64>,
        limit: Option<i64>,
        source: Option<&str>,
        chains: Option<&[&str]>,
    ) -> Result<TopCalls> {
        self.get(&with_query(
            "/public/calls/top",
            &[
                ("days", days.map(|n| n.to_string())),
                ("limit", limit.map(|n| n.to_string())),
                ("source", source.map(str::to_string)),
                ("chains", chains_param(chains)?),
            ],
        ))
        .await
    }

    /// `GET /public/wallets/{address}/pnl`. Trading PnL per token for any
    /// Solana wallet, from its swaps. No key needed. An EVM address answers
    /// 422: its moves are on [`Client::wallet_activity`].
    pub async fn wallet_pnl(&self, address: &str) -> Result<WalletPnl> {
        self.get(&format!("/public/wallets/{}/pnl", seg(address))).await
    }

    /// `GET /public/wallets/positions`. Open LP positions of the curated
    /// wallets on Meteora, Orca and Raydium.
    pub async fn tracked_lps(&self) -> Result<TrackedLps> {
        self.get("/public/wallets/positions").await
    }

    // -- pool market lists (0.13.0): no key required ------------------------

    /// `GET <web>/pools/board?view=&q=`. The Meteora DLMM pool board the app's
    /// own list shows.
    ///
    /// `view` picks a different UPSTREAM QUERY, not a re-sort of one page:
    /// `hot` (most fees in 24h, TVL over $50K; the default), `new` (created in
    /// the last 24h, most fees first, TVL over $10K), `volume` and `tvl`.
    /// `search` filters by symbol, name or pool/mint address. Served from the
    /// web app origin ([`Client::web_url`]), no key needed.
    ///
    /// Meteora only: for one board across every live venue, use
    /// [`Client::opportunities`].
    pub async fn hot_pools(&self, view: Option<&str>, search: Option<&str>) -> Result<PoolBoard> {
        self.get_web(&with_query(
            "/pools/board",
            &[
                ("view", view.map(str::to_string)),
                ("q", search.map(str::to_string)),
            ],
        ))
        .await
    }

    /// `GET <web>/discover/feed`. The Discover board: LP opportunities across
    /// Meteora DLMM, Meteora DAMM v2, Orca Whirlpools and Raydium CLMM in one
    /// read, each row with both token legs' risk reads and per-window volume
    /// and fees.
    ///
    /// Check `ok`: a source that did not answer leaves its rows out and the
    /// flag false, and nothing is substituted. Served from the web app origin
    /// ([`Client::web_url`]), no key needed.
    pub async fn opportunities(&self) -> Result<OppBoard> {
        self.get_web("/discover/feed").await
    }

    /// `GET /dex/dlmm/pools?page&pageSize&sortBy&q`. The venue's paginated
    /// Meteora DLMM pool list, with live metrics per row.
    ///
    /// `sort_by` is one of `tvl`, `volume_24h`, `fees_24h`,
    /// `fee_tvl_ratio_24h`, `apr`, `apy`, `bin_step`, `pool_created_at`,
    /// descending unless `:asc` is appended (the server default is
    /// `tvl:desc`). `page` is 1-based; `page_size` 1 to 100, default 50.
    /// `search` matches symbol, name or address. No key needed.
    ///
    /// Mind the units on [`DlmmPool::apr`]: percent per DAY, not annual.
    pub async fn dlmm_pools(
        &self,
        page: Option<u32>,
        page_size: Option<u32>,
        sort_by: Option<&str>,
        search: Option<&str>,
    ) -> Result<DlmmPoolPage> {
        let path = with_query(
            "/dex/dlmm/pools",
            &[
                ("page", page.map(|n| n.to_string())),
                ("pageSize", page_size.map(|n| n.to_string())),
                ("sortBy", sort_by.map(str::to_string)),
                ("q", search.map(str::to_string)),
            ],
        );
        let envelope: DexData<DlmmPoolPage> = self.get(&path).await?;
        Ok(envelope.data)
    }

    // -- EVM chains: Ethereum, Arbitrum, Base, BNB Chain, Robinhood Chain (0.15.0)

    /// `GET /public/evm/chains`. Every chain, its gas coin and its venues.
    /// No key needed.
    pub async fn evm_chains(&self) -> Result<EvmChains> {
        self.get("/public/evm/chains").await
    }

    /// `GET /v1/evm/chains`. The same body as [`Client::evm_chains`], on the
    /// API key's budget instead of the per-IP limit. Every `_keyed` EVM read
    /// is that same trade.
    pub async fn evm_chains_keyed(&self) -> Result<EvmChains> {
        self.get("/v1/evm/chains").await
    }

    /// `GET /public/evm/{chain}/board?venue=`. One chain's pool board.
    ///
    /// `chain` is `ethereum`, `arbitrum`, `base`, `bsc`, `robinhood` or `elysium`.
    /// `venue` keeps one venue's pools (an id from
    /// [`crate::evm::EVM_VENUES`] that runs on that chain; any other answers
    /// 400). Each [`EvmPool`] carries its CAIP id, fee tier, whether the fee
    /// is dynamic, TVL, volume and LP fees per window, the farm and
    /// [`EvmPool::flags`]. The board is a snapshot the server refreshes by
    /// itself, so the call reads no chain; [`EvmBoard::ready`] is false, with
    /// no pools, until its first read has finished. The rows come unsorted.
    pub async fn evm_pools(&self, chain: &str, venue: Option<&str>) -> Result<EvmBoard> {
        self.get(&evm_board_path("/public/evm", chain, venue)).await
    }

    /// `GET /v1/evm/{chain}/board?venue=`. [`Client::evm_pools`] on the key.
    pub async fn evm_pools_keyed(&self, chain: &str, venue: Option<&str>) -> Result<EvmBoard> {
        self.get(&evm_board_path("/v1/evm", chain, venue)).await
    }

    /// `GET /public/evm/pools/{id}`. One pool by its CAIP id:
    /// `eip155:<chainId>:0x<address>`, or the four part form for a Uniswap v4
    /// or PancakeSwap Infinity CL pool ([`crate::evm::pool_id`],
    /// [`crate::evm::v4_pool_id`]). An id that is not one answers 400, an
    /// unknown pool 404.
    pub async fn evm_pool(&self, pool_id: &str) -> Result<EvmPool> {
        self.get(&format!("/public/evm/pools/{}", seg(pool_id))).await
    }

    /// `GET /v1/evm/pools/{id}`. [`Client::evm_pool`] on the key.
    pub async fn evm_pool_keyed(&self, pool_id: &str) -> Result<EvmPool> {
        self.get(&format!("/v1/evm/pools/{}", seg(pool_id))).await
    }

    /// `GET /public/evm/tokens/{id}`. One token by its CAIP id.
    ///
    /// The zero address is the chain's gas coin
    /// ([`crate::evm::native_token_id`]), whose `price_usd` is the ETH or BNB
    /// price. Use it to turn the base unit amounts of
    /// [`Withdrawal::received`] into whole tokens.
    pub async fn evm_token(&self, token_id: &str) -> Result<EvmToken> {
        self.get(&format!("/public/evm/tokens/{}", seg(token_id))).await
    }

    /// `GET /v1/evm/tokens/{id}`. [`Client::evm_token`] on the key.
    pub async fn evm_token_keyed(&self, token_id: &str) -> Result<EvmToken> {
        self.get(&format!("/v1/evm/tokens/{}", seg(token_id))).await
    }

    /// `GET /v1/evm/{chain}/open-cost?dex=&pool=&stake=`. What the first open
    /// costs, with the rates an agent YOU create pays.
    ///
    /// The measured gas of the first open at the live fee, the reserve kept
    /// back for the exit, the least the agent wallet must hold, and ponk's
    /// two fee rates as an API key pays them: the activation fee on the first
    /// open, once, and the performance fee on fees earned. `stake` defaults to true on the server where
    /// the venue has a farm, because a staked open costs more gas. A venue
    /// that does not run on `chain` answers 422. Needs a key; see
    /// [`Client::evm_open_cost_public`] for the keyless quote.
    pub async fn evm_open_cost(
        &self,
        chain: &str,
        dex: &str,
        pool: Option<&str>,
        stake: Option<bool>,
    ) -> Result<EvmOpenCost> {
        self.get(&evm_open_cost_path("/v1/evm", chain, dex, pool, stake)).await
    }

    /// `GET /public/evm/{chain}/open-cost`. The same quote with no key. Its
    /// two fee rates are those of an agent created on ponk.exchange, not of one
    /// this crate creates.
    pub async fn evm_open_cost_public(
        &self,
        chain: &str,
        dex: &str,
        pool: Option<&str>,
        stake: Option<bool>,
    ) -> Result<EvmOpenCost> {
        self.get(&evm_open_cost_path("/public/evm", chain, dex, pool, stake)).await
    }

    /// `GET /v1/evm/{chain}/open-cost` with every parameter, a shape quote
    /// included (see [`OpenCostQuery`]). With `shape` set, the answer's
    /// [`EvmOpenCost::shape`] is the count of ranges the agent would open now
    /// and the gas of opening and later closing each count against the 3%
    /// limit, where shapes are switched on. Needs a key.
    pub async fn evm_open_cost_with(&self, chain: &str, query: &OpenCostQuery) -> Result<EvmOpenCost> {
        self.get(&query.path("/v1/evm", chain)).await
    }

    /// The same quote on the keyless public route, with the fee rates of an
    /// agent created on ponk.exchange.
    pub async fn evm_open_cost_public_with(&self, chain: &str, query: &OpenCostQuery) -> Result<EvmOpenCost> {
        self.get(&query.path("/public/evm", chain)).await
    }

    /// `POST /v1/agents`. Create an agent on an EVM chain.
    ///
    /// Build the body with [`NewAgent::evm_range`] (a range venue: the range
    /// as `down_pct` and `up_pct`, positive fractions) or
    /// [`NewAgent::evm_full_range`] (`uniswap_v2`, `pancakeswap_v2`,
    /// `aerodrome_classic`: compound and hold), then
    /// [`NewAgent::stake`], [`NewAgent::withdrawal_address`] and
    /// [`NewAgent::dry_run`] as needed. The strategy ids are the Solana ones;
    /// Degen Mode (`entry_agent`) is not offered on an EVM venue, and the
    /// agent opens its own position, so `position_address` is refused here
    /// before anything is sent.
    ///
    /// An agent created here pays the API rates for its whole life: an
    /// activation fee on its first open, once, and a performance fee on the
    /// fees it earns ([`Agent::activation_fee_bps`], [`Agent::managed_fee_bps`]).
    ///
    /// NOTHING IS FUNDED OR SIGNED BY THIS CALL. The agent acts only after
    /// you sign its mandate with your own wallets on ponk.exchange (two
    /// signatures: the Solana login wallet, then the EVM wallet that will
    /// receive withdrawals; [`crate::evm::fund_link`] is the page) and send
    /// the chain's gas coin to its address
    /// ([`Client::create_agent_wallet`]). A refusal is a 422 with a plain
    /// sentence: the venue is not on that chain, the pool is not a pool of
    /// that venue, a v4 hook an agent cannot use.
    ///
    /// A liquidity shape is [`NewAgent::shape`] and
    /// [`NewAgent::shape_ranges`]. A shape on a full-range venue, or a range
    /// count on a venue outside [`crate::evm::SHAPE_VENUES`], is
    /// [`Error::InvalidArgument`] here before anything is sent.
    pub async fn create_evm_agent(&self, agent: &NewAgent) -> Result<Agent> {
        match agent.chain.as_deref() {
            Some(chain) if crate::evm::is_evm_chain(chain) => {}
            other => {
                return Err(Error::InvalidArgument(format!(
                    "chain must be one of ethereum, arbitrum, base, bsc, robinhood, elysium, got {}. \
                     For a Solana agent use create_agent.",
                    other.map(|c| format!("'{c}'")).unwrap_or_else(|| "none".into())
                )))
            }
        }
        if agent.position_address.is_some() {
            return Err(Error::InvalidArgument(
                "an agent on an EVM chain opens its own position, so leave position_address unset".into(),
            ));
        }
        if agent.pool_address.is_none() {
            return Err(Error::InvalidArgument(
                "an agent on an EVM chain needs pool_address, the pool's CAIP id".into(),
            ));
        }
        let shape = agent
            .config
            .get("liquidity_shape")
            .or_else(|| agent.config.get("knobs").and_then(|k| k.get("liquidity_shape")));
        let ranges = agent.config.get("evm").and_then(|e| e.get("shape_ranges"));
        if (shape.is_some() || ranges.is_some()) && crate::evm::is_full_range_venue(&agent.dex) {
            return Err(Error::InvalidArgument(format!(
                "{} is a full-range venue: a position there is a share of the whole pool and takes no shape",
                agent.dex
            )));
        }
        let chain = agent.chain.as_deref().unwrap_or_default();
        if ranges.is_some() && !crate::evm::is_shape_venue(&agent.dex, chain) {
            return Err(Error::InvalidArgument(format!(
                "{} on {chain} opens one range, so shape_ranges does not apply there. Shapes open as \
                 several ranges on Uniswap v3 on Arbitrum, Ethereum and Robinhood Chain, Uniswap v4 on \
                 Arbitrum and Ethereum, PancakeSwap v3 and Infinity CL on BNB Chain, and Aerodrome \
                 Slipstream on Base.",
                agent.dex
            )));
        }
        self.create_agent(agent).await
    }

    /// `PATCH /v1/agents/{id}/config` with `{"evm": {"stake": stake}}`.
    ///
    /// Turn staking for farm rewards on or off for an EVM agent on
    /// `pancakeswap_v3`, `aerodrome_slipstream` or `aerodrome_classic`.
    /// Applies from the next open or recenter and moves nothing now. Any
    /// other venue answers 422.
    pub async fn set_stake_rewards(&self, agent_id: &str, stake: bool) -> Result<Agent> {
        self.update_config(agent_id, &crate::evm::stake_config(stake)).await
    }

    /// `POST /copilot/evm/plans`. Plan one sentence that names an EVM chain,
    /// for example `"$200 in the top 5 bnb pools"`.
    ///
    /// The grammar is closed and deterministic, with no language model:
    /// dollars (`$200`, `200 usd`, `$1.5k`), a pool count (`top 5`,
    /// `3 pools`, 1 to 10 per chain), one or more chains (`bnb`, `arbitrum`,
    /// `base`, `elysium`, `ethereum`, `robinhood`, `solana`), optional venues, risk
    /// (`careful`, `balanced`, `aggressive`) and a range (`8%`). One amount
    /// is the whole budget, split evenly across the chains named, or one
    /// amount goes in front of each chain (`$60 in bnb and $40 in solana`).
    /// Amounts are DOLLARS ONLY.
    ///
    /// Answers at once and creates nothing. A sentence it cannot plan comes
    /// back with `state` `refused` and `refusal`, not as an `Err`. Plans last
    /// 15 minutes. Needs an API key; `fees` on the answer is the fee sentence
    /// for that caller.
    pub async fn copilot_evm_plan(&self, text: &str) -> Result<EvmPlan> {
        self.post("/copilot/evm/plans", Some(&serde_json::json!({ "text": text })), self.timeout)
            .await
    }

    /// [`Client::copilot_evm_plan`] with a liquidity shape and a side,
    /// appended to the sentence in the grammar's own words (`", curve
    /// shape"`, `", one sided below"`). `shape` is `spot`, `curve` or
    /// `bid_ask` ([`crate::evm::PLAN_SHAPES`]); `one_sided` is `below` or
    /// `above`. Curve and Bid-Ask open as several ranges managed as one
    /// position on the venues in [`crate::evm::SHAPE_VENUES`]; with no venue
    /// named the plan ranks that chain's pools of that venue. Each leg then
    /// carries [`EvmPlanLeg::shape`]: its kind, the ranges at current gas and
    /// the gas of opening and later closing them against the 3% limit. On any
    /// other venue the leg opens one range and says where the shape opens as
    /// several.
    pub async fn copilot_evm_plan_shaped(
        &self,
        text: &str,
        shape: Option<&str>,
        one_sided: Option<&str>,
    ) -> Result<EvmPlan> {
        let text = evm_plan_sentence(text, shape, one_sided)?;
        self.copilot_evm_plan(&text).await
    }

    /// `GET /copilot/evm/plans/{id}`. The same plan, readable only by its maker.
    pub async fn copilot_evm_get_plan(&self, plan_id: &str) -> Result<EvmPlan> {
        self.get(&format!("/copilot/evm/plans/{}", seg(plan_id))).await
    }

    /// `POST /copilot/evm/plans/{id}/start`. Create one agent per leg.
    ///
    /// MOVES NO MONEY. The plan comes back with `state` `started`, `agents`
    /// (each with its `agent_id` and the amount of the chain's coin to send
    /// it, or `created` false with the sentence that says why), `sign_urls`,
    /// the ponk.exchange pages where your own wallets sign each agent's
    /// mandate and fund it, and `fleet_id`: the agents form a copilot fleet,
    /// so [`Client::copilot_fleet`], [`Client::copilot_stop_fleet`] and
    /// [`Client::copilot_tighten_stop`] act on them. A second start returns
    /// the same answer and creates nothing. Needs a `trade` key. Takes the
    /// fund timeout.
    pub async fn copilot_evm_start(&self, plan_id: &str) -> Result<EvmPlan> {
        self.post(
            &format!("/copilot/evm/plans/{}/start", seg(plan_id)),
            None::<&()>,
            self.fund_timeout,
        )
        .await
    }

    /// `GET /agents/evm/fleet`. Every EVM agent you own and what each needs.
    ///
    /// Each row has the agent's own address, its mandate status and expiry,
    /// and `needs`. `sign_urls` are the pages that fund and authorize the
    /// ones still running. [`Client::fleet`] lists the same agents beside the
    /// Solana ones, with wallet and performance. Needs an API key.
    pub async fn evm_fleet(&self) -> Result<EvmFleet> {
        self.get("/agents/evm/fleet").await
    }

    // -- the copilot (0.8.0) -------------------------------------------------

    /// `POST /copilot/parse`. Read one sentence with ponk's closed grammar.
    ///
    /// Pure on the server: reads nothing, writes nothing. `ok` false carries
    /// `refusal`. No language model runs anywhere. Needs an API key.
    pub async fn copilot_parse(&self, text: &str) -> Result<CopilotParse> {
        self.post("/copilot/parse", Some(&serde_json::json!({ "text": text })), self.timeout)
            .await
    }

    /// `POST /copilot/plans`. Start building a plan from one sentence.
    ///
    /// Returns at once with `state` `building`; poll [`copilot_get_plan`] (or
    /// use [`copilot_wait`]). Creates nothing and moves nothing. Plans last 15
    /// minutes.
    ///
    /// [`copilot_get_plan`]: Client::copilot_get_plan
    /// [`copilot_wait`]: Client::copilot_wait
    pub async fn copilot_plan(&self, text: &str) -> Result<CopilotPlan> {
        self.post("/copilot/plans", Some(&serde_json::json!({ "text": text })), self.timeout)
            .await
    }

    /// `GET /copilot/plans/{id}`. The plan, its progress and its replay.
    pub async fn copilot_get_plan(&self, plan_id: &str) -> Result<CopilotPlan> {
        self.get(&format!("/copilot/plans/{}", seg(plan_id))).await
    }

    /// `POST /copilot/plans/{id}/replay`. Replay every leg over the last 30
    /// days. The replay runs on the server; poll the plan until `replay.state`
    /// is `done`. It is one past window, not a forecast.
    pub async fn copilot_replay(&self, plan_id: &str) -> Result<CopilotPlan> {
        self.post(
            &format!("/copilot/plans/{}/replay", seg(plan_id)),
            None::<&()>,
            self.timeout,
        )
        .await
    }

    /// Poll a plan until it is ready (and replayed, with `replay = true`) or
    /// refused.
    ///
    /// Starts the replay once the plan is ready when it has not run. Returns
    /// the last read when `timeout` passes, so check `state` and `replay.state`
    /// rather than assuming it finished. `sleep` is how this waits between
    /// polls: pass your runtime's timer, for example
    /// `|d| tokio::time::sleep(d)`, which keeps this crate free of a runtime
    /// of its own.
    pub async fn copilot_wait<S, Fut>(
        &self,
        plan_id: &str,
        replay: bool,
        timeout: Duration,
        mut sleep: S,
    ) -> Result<CopilotPlan>
    where
        S: FnMut(Duration) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let deadline = std::time::Instant::now() + timeout;
        let mut asked = false;
        loop {
            let plan = self.copilot_get_plan(plan_id).await?;
            let rstate = plan.replay.as_ref().and_then(|r| r.state.clone());
            if plan.state.as_deref() == Some("ready")
                && replay
                && rstate.as_deref() == Some("idle")
                && !asked
            {
                asked = true;
                self.copilot_replay(plan_id).await?;
                continue;
            }
            let settled = matches!(plan.state.as_deref(), Some("refused") | Some("expired"))
                || (plan.state.as_deref() == Some("ready")
                    && (!replay || rstate.as_deref() == Some("done")));
            if settled || std::time::Instant::now() >= deadline {
                return Ok(plan);
            }
            let ms = plan.poll_after_ms.unwrap_or(2000).max(1000) as u64;
            sleep(Duration::from_millis(ms)).await;
        }
    }

    /// `POST /copilot/plans/{id}/start`. Create the agents and prepare the
    /// funding.
    ///
    /// The agents are created in dry run, each with its own empty managed
    /// wallet, and the funding comes back as UNSIGNED transfers from your
    /// wallet plus `sign_url`, the ponk.exchange page where your wallet signs
    /// them and then one custody mandate per agent. NOTHING MOVES until your
    /// wallet signs; this client never signs. A plan starts at most once. Takes
    /// the fund timeout.
    pub async fn copilot_start(&self, plan_id: &str) -> Result<CopilotStart> {
        self.post(
            &format!("/copilot/plans/{}/start", seg(plan_id)),
            None::<&()>,
            self.fund_timeout,
        )
        .await
    }

    /// `GET /copilot/fleets`. Every fleet this wallet started from a plan.
    pub async fn copilot_fleets(&self) -> Result<Vec<CopilotFleetSummary>> {
        self.get("/copilot/fleets").await
    }

    /// `GET /copilot/fleets/{id}`. The fleet live: totals, the stop now, every
    /// agent. USD figures the server could not price are `None`, never zero.
    pub async fn copilot_fleet(&self, fleet_id: &str) -> Result<CopilotFleet> {
        self.get(&format!("/copilot/fleets/{}", seg(fleet_id))).await
    }

    /// `POST /copilot/fleets/{id}/stop`. Close every agent in this fleet.
    ///
    /// Each agent is stopped, its position closed and its own wallet swept to
    /// your linked wallet through the managed exit under the mandate you
    /// signed; the destination cannot be named. On a fleet that is `stopping`
    /// with failed exits, calling again retries ONLY those exits; on a stopped
    /// fleet it answers 409. Takes the fund timeout.
    pub async fn copilot_stop_fleet(&self, fleet_id: &str) -> Result<FleetBatch> {
        self.post(
            &format!("/copilot/fleets/{}/stop", seg(fleet_id)),
            None::<&()>,
            self.fund_timeout,
        )
        .await
    }

    /// `POST /copilot/fleets/{id}/stop-rule`. Make the fleet stop tighter.
    ///
    /// `drawdown_pct` is percent below what went in, 1 to 50. Only a tighter
    /// (smaller) stop than the current one is accepted, and only while the
    /// fleet is active: a looser one answers 422.
    pub async fn copilot_tighten_stop(
        &self,
        fleet_id: &str,
        drawdown_pct: f64,
    ) -> Result<CopilotFleetSummary> {
        self.post(
            &format!("/copilot/fleets/{}/stop-rule", seg(fleet_id)),
            Some(&serde_json::json!({ "drawdown_pct": drawdown_pct })),
            self.timeout,
        )
        .await
    }

    /// `POST /copilot/fleets/{id}/stop-rule` with `stop_pct`. Every open
    /// Perpetuals agent of the fleet moves its own stop to `stop_pct` percent
    /// from the price, closer only.
    ///
    /// Each agent says what it did in [`PerpFleetStop::answers`] (a stop that
    /// is not tighter is left where it is). Only on an active Perpetuals
    /// fleet; an LP fleet answers 422. `stop_pct` is more than 0 and under 90.
    /// Needs a `trade` key.
    pub async fn copilot_tighten_agent_stops(&self, fleet_id: &str, stop_pct: f64) -> Result<PerpFleetStop> {
        let path = format!("/copilot/fleets/{}/stop-rule", seg(fleet_id));
        let value: serde_json::Value = self
            .post(&path, Some(&serde_json::json!({ "stop_pct": stop_pct })), self.timeout)
            .await?;
        PerpFleetStop::from_value(value).map_err(|e| Error::Decode { path, message: e.to_string() })
    }

    /// `POST /copilot/fleets/{id}/pause`. Pause every agent of an active
    /// fleet, one batch item per agent. A paused Perpetuals agent opens
    /// nothing new and keeps its resting stop and Liquidation Guard. A fleet
    /// that is closing or closed answers 409. Needs a `trade` key.
    pub async fn copilot_pause_fleet(&self, fleet_id: &str) -> Result<FleetBatch> {
        self.post(&format!("/copilot/fleets/{}/pause", seg(fleet_id)), None::<&()>, self.timeout)
            .await
    }

    /// `POST /copilot/fleets/{id}/resume`. Resume every agent of an active fleet.
    pub async fn copilot_resume_fleet(&self, fleet_id: &str) -> Result<FleetBatch> {
        self.post(&format!("/copilot/fleets/{}/resume", seg(fleet_id)), None::<&()>, self.timeout)
            .await
    }

    // -- Perpetuals on Hyperliquid (0.18.0) ----------------------------------

    /// `GET /public/perp/markets`. Every Hyperliquid Perpetuals market.
    ///
    /// No key needed. `q` keeps coins starting with that text (an exact coin
    /// leads); `sort` is one of [`crate::perpetuals::MARKET_SORTS`] (`volume`
    /// by default), largest first, a market whose figure is unknown last.
    /// From one server read of Hyperliquid refreshed every 5 seconds; `stale`
    /// and `last_error` say when the read is older. A server with Perpetuals
    /// reads switched off answers 503 (`perp_reads_off`).
    pub async fn perp_markets(&self, q: Option<&str>, sort: Option<&str>, limit: Option<u32>) -> Result<PerpBoard> {
        self.get(&with_query(
            "/public/perp/markets",
            &[
                ("q", q.map(str::to_string)),
                ("sort", sort.map(str::to_string)),
                ("limit", limit.map(|l| l.to_string())),
            ],
        ))
        .await
    }

    /// `GET /public/perp/markets/{id}`. One market, by `perp:hyperliquid:BTC`
    /// or the bare coin (`BTC`). An unlisted one is a 404.
    pub async fn perp_market(&self, market: &str) -> Result<PerpMarketRead> {
        self.get(&format!("/public/perp/markets/{}", seg(market))).await
    }

    /// `GET /public/perp/markets/{id}/candles`. Price candles, oldest first.
    /// `interval` is one of [`crate::perpetuals::CANDLE_INTERVALS`] (`1h` by
    /// default), `bars` 1 to 5000 (200 by default). No key needed.
    pub async fn perp_candles(&self, market: &str, interval: Option<&str>, bars: Option<u32>) -> Result<PerpCandles> {
        self.get(&with_query(
            &format!("/public/perp/markets/{}/candles", seg(market)),
            &[("interval", interval.map(str::to_string)), ("bars", bars.map(|b| b.to_string()))],
        ))
        .await
    }

    /// `GET /public/perp/markets/{id}/funding`. Applied hourly funding over
    /// `days` (1 to 30, 7 by default), oldest first. No key needed.
    pub async fn perp_funding_history(&self, market: &str, days: Option<u32>) -> Result<PerpFundingHistory> {
        self.get(&with_query(
            &format!("/public/perp/markets/{}/funding", seg(market)),
            &[("days", days.map(|d| d.to_string()))],
        ))
        .await
    }

    /// `GET /public/wallets/{address}/perp`. A 0x wallet's Hyperliquid account
    /// and open positions, read now (cached 5 seconds). No key needed.
    pub async fn perp_wallet(&self, address: &str) -> Result<PerpWallet> {
        self.get(&format!("/public/wallets/{}/perp", seg(address))).await
    }

    /// `GET /public/wallets/{address}/perp/pnl`. A 0x wallet's Perpetuals PnL
    /// over 30 days from its own fills. Funding is not in these figures.
    pub async fn perp_wallet_pnl(&self, address: &str) -> Result<PerpWalletPnl> {
        self.get(&format!("/public/wallets/{}/perp/pnl", seg(address))).await
    }

    /// `GET /public/wallets/perp/book`. Who is long and who is short among
    /// the curated wallets, optionally on one market (a coin or a market id).
    pub async fn perp_book(&self, market: Option<&str>) -> Result<PerpBook> {
        self.get(&with_query("/public/wallets/perp/book", &[("market", market.map(str::to_string))]))
            .await
    }

    /// `GET /public/perp/markets/{id}/book`. One market's order book now,
    /// bids and asks best first, with the mid and the spread. `sig_figs`
    /// groups prices to 2 to 5 significant figures; `None` is full precision.
    /// No key needed. ([`Client::perp_book`] is the curated wallets' long and
    /// short book, a different read.)
    pub async fn perp_order_book(&self, market: &str, sig_figs: Option<u32>) -> Result<PerpOrderBook> {
        if let Some(n) = sig_figs {
            if !crate::perpetuals::BOOK_SIG_FIGS.contains(&n) {
                return Err(Error::InvalidArgument("sig_figs is 2 to 5, or None for full precision".into()));
            }
        }
        self.get(&with_query(
            &format!("/public/perp/markets/{}/book", seg(market)),
            &[("sigFigs", sig_figs.map(|n| n.to_string()))],
        ))
        .await
    }

    /// `GET /public/perp/results`. Ponk's live Perpetuals agents' real trades,
    /// newest first: entry and exit, realized after Hyperliquid's trading fees
    /// and funding, ROE on the margin. `market` narrows it to one; `limit` is
    /// 1 to 100 (50 by default). No key needed.
    pub async fn perp_results(&self, market: Option<&str>, limit: Option<u32>) -> Result<PerpResults> {
        if let Some(n) = limit {
            if n == 0 || n > crate::perpetuals::MAX_RESULTS {
                return Err(Error::InvalidArgument("limit is 1 to 100".into()));
            }
        }
        self.get(&with_query(
            "/public/perp/results",
            &[("market", market.map(str::to_string)), ("limit", limit.map(|n| n.to_string()))],
        ))
        .await
    }

    /// `POST /public/perp/parse`. Read one Perpetuals sentence, touching no
    /// account: an open (`long btc 3x 500 stop 3 tp 10`), a close (`close my
    /// sol short`) or a stop tightening (`tighten btc stop to 2%`).
    pub async fn perp_parse(&self, text: &str) -> Result<PerpParse> {
        self.post("/public/perp/parse", Some(&serde_json::json!({ "text": text })), self.timeout)
            .await
    }

    /// `GET /v1/perp-agents`. Your Perpetuals agents, newest first.
    pub async fn perp_agents(&self) -> Result<Vec<PerpAgentRow>> {
        self.get("/v1/perp-agents").await
    }

    /// `GET /v1/perp-agents/{id}`. The agent as it stands: its trade, its
    /// Hyperliquid account and position, the newest decision with its
    /// reason, realized net against the high-water mark, and any exit in
    /// progress. Another account's agent, or an LP agent, is a 404.
    pub async fn perp_agent(&self, agent_id: &str) -> Result<PerpAgent> {
        self.get(&format!("/v1/perp-agents/{}", seg(agent_id))).await
    }

    /// `GET /v1/perp-agents/{id}/balances`. The agent's Hyperliquid account
    /// now; `unavailable` says why when it is not read.
    pub async fn perp_agent_balances(&self, agent_id: &str) -> Result<PerpAccount> {
        self.get(&format!("/v1/perp-agents/{}/balances", seg(agent_id))).await
    }

    /// `GET /v1/perp-agents/{id}/ledger`. Orders, fills, funding payments,
    /// Ponk fee transfers and withdrawals, newest first.
    pub async fn perp_agent_ledger(&self, agent_id: &str) -> Result<PerpLedger> {
        self.get(&format!("/v1/perp-agents/{}/ledger", seg(agent_id))).await
    }

    /// `GET /v1/perp-agents/{id}/decisions`. Why the agent did or did not
    /// act, newest first: one row per change of decision. At most 200.
    pub async fn perp_agent_decisions(&self, agent_id: &str) -> Result<Vec<PerpDecision>> {
        self.get(&format!("/v1/perp-agents/{}/decisions", seg(agent_id))).await
    }

    /// `GET /v1/perp-agents/{id}/exit-card`. The closing card. A 404 until
    /// something has closed.
    pub async fn perp_agent_exit_card(&self, agent_id: &str) -> Result<PerpExitCard> {
        self.get(&format!("/v1/perp-agents/{}/exit-card", seg(agent_id))).await
    }

    /// `POST /v1/perp-agents/preview`. Every create gate on live prices,
    /// creating nothing. `ok` true carries the ticket and the rates the
    /// authorization will state; `ok` false the sentence the gates refused
    /// it with (a stop at or past the liquidation price is refused, naming a
    /// stop that would work). `warnings` is what the confirm step warns
    /// about; `needs_confirmation` is true above 10x OR with the stop-room
    /// warning (the stop is inside liquidation but liquidation is closer than
    /// twice its distance), where create needs
    /// [`crate::perpetuals::PerpTrade::confirmation_text`], and
    /// `confirmation_warnings` is what that typed name acknowledges. Only the
    /// server knows the stop-room warning, so read it here rather than
    /// guessing from the leverage.
    pub async fn preview_perp_agent(&self, trade: &crate::perpetuals::PerpTrade) -> Result<PerpPreview> {
        trade.check()?;
        self.post("/v1/perp-agents/preview", Some(trade), self.timeout).await
    }

    /// `POST /v1/perp-agents`. Create a typed trade as a Perpetuals agent.
    ///
    /// Build the body with [`crate::perpetuals::PerpTrade`]: the coin, `long`
    /// or `short` (the agent never reverses it), isolated leverage from 1 up
    /// to the market's own maximum, the USDC it trades with (at least 10) and
    /// the stop in percent from the entry (required). The ticket is built
    /// from live prices first; a ticket the gates refuse creates nothing and
    /// answers 422 with the sentence, as does leverage above the market's
    /// maximum and a stop at or past the liquidation price (naming a stop
    /// that would work). ABOVE 10X, OR WITH THE STOP-ROOM WARNING, the
    /// warnings must be acknowledged: preview first, show the user the
    /// preview's `confirmation_warnings`, have them type the agent's name and
    /// set it with [`crate::perpetuals::PerpTrade::confirmation_text`]. One
    /// name acknowledges every such warning. Without it the server answers
    /// 422 with the warnings and "To go ahead, type the agent's name (NAME)
    /// to confirm." Preview first is how a client shows the user the
    /// warnings: never set a typed name the user has not been shown the
    /// preview's `confirmation_warnings` for. The name acknowledges only the
    /// warnings this ticket raises; one raised later is acknowledged with
    /// [`Client::perp_acknowledge`]. The user's stop is never loosened and
    /// Liquidation Guard never moves it: the guard places a stop of its own
    /// only when the user's would fire too close to liquidation or past it,
    /// keeps one, moves only its own, and cancels it once the user's stop
    /// fires first with room again. Once the trade is in profit the agent moves the stop to
    /// break-even and then trails it, only ever toward profit.
    /// `warnings` says
    /// what the agent opens with a warning about. Needs a `trade` key;
    /// an agent created with a key is on the API rates, which `fees` states.
    ///
    /// NOTHING IS SIGNED OR FUNDED BY THIS CALL. The agent trades only once
    /// its owner authorizes it in the app with their wallet and funds its
    /// Hyperliquid account. A practice trade needs neither.
    pub async fn create_perp_agent(&self, trade: &crate::perpetuals::PerpTrade) -> Result<PerpCreated> {
        trade.check()?;
        self.post("/v1/perp-agents", Some(trade), self.timeout).await
    }

    /// `POST /v1/perp-agents/say`. One sentence, the same answer as on the
    /// web, Telegram and the MCP. An open creates an agent (`id` set); a
    /// close (needs `confirm`) or a stop tightening goes to your one running
    /// agent on that market (`request` set). More than one that fits is
    /// refused with a sentence naming them. An open that needs an
    /// acknowledgement (above 10x, or at any leverage a stop that leaves
    /// liquidation closer than twice its distance) answers 422 with the
    /// warnings first and creates nothing; the same sentence again through
    /// [`Client::perp_say_confirmed`], with the agent's name typed by the
    /// user, acknowledges them. `confirm` never does. Needs a `trade` key.
    pub async fn perp_say(&self, text: &str, confirm: bool) -> Result<PerpCreated> {
        let body = if confirm {
            serde_json::json!({ "text": text, "confirm": true })
        } else {
            serde_json::json!({ "text": text })
        };
        self.post("/v1/perp-agents/say", Some(&body), self.timeout).await
    }

    /// [`Client::perp_say`] with the warnings acknowledged, at any leverage
    /// (a 5x line whose stop leaves too little room needs it too):
    /// `confirmation_text` is the agent's name (its market, like `BTC`, in
    /// any case) as the user typed it after the warnings the first answer
    /// stated. The server checks it; a wrong one answers 422 and nothing is
    /// made.
    pub async fn perp_say_confirmed(&self, text: &str, confirmation_text: &str) -> Result<PerpCreated> {
        let body = serde_json::json!({ "text": text, "confirmationText": confirmation_text });
        self.post("/v1/perp-agents/say", Some(&body), self.timeout).await
    }

    /// `POST /v1/perp-agents/{id}/close`. Close the position; the funds stay
    /// on the agent's Hyperliquid account and it opens nothing new.
    /// `confirm` must be true, or [`Error::InvalidArgument`] and nothing is
    /// sent. Recorded as a request, and the agent is woken to carry it out at
    /// once rather than at its next scheduled check. Needs a `trade` key.
    pub async fn close_perp_agent(&self, agent_id: &str, confirm: bool) -> Result<PerpOwnerAnswer> {
        if !confirm {
            return Err(Error::InvalidArgument("confirm must be true to close the position. Nothing was sent.".into()));
        }
        self.post(
            &format!("/v1/perp-agents/{}/close", seg(agent_id)),
            Some(&serde_json::json!({ "confirm": true })),
            self.timeout,
        )
        .await
    }

    /// `POST /v1/perp-agents/{id}/acknowledge`. Acknowledge a warning the
    /// agent's entry is waiting on.
    ///
    /// When the decision feed says `perp_entry_needs_acknowledgement` ("Not
    /// opened yet: ..."), prices moved since the agent was set up and its
    /// trade now raises a warning (liquidation less than twice the stop away)
    /// that was not acknowledged then; nothing opens until it is. Call this
    /// first with `None`: `confirmation_warnings` are the warnings to show
    /// the user and `name` the name they type; nothing changes. Then call it
    /// with `Some(typed)`, the name exactly as the user typed it, never
    /// filled in for them. A name that does not match changes nothing. A
    /// match records the warnings and the agent opens on its next check with
    /// the stop the user chose. Moves no funds. Needs a `trade` key.
    pub async fn perp_acknowledge(&self, agent_id: &str, confirmation_text: Option<&str>) -> Result<PerpAcknowledged> {
        let body = match confirmation_text {
            Some(t) => serde_json::json!({ "confirmationText": t }),
            None => serde_json::json!({}),
        };
        self.post(&format!("/v1/perp-agents/{}/acknowledge", seg(agent_id)), Some(&body), self.timeout).await
    }

    /// `POST /v1/perp-agents/{id}/stop`. Move the stop closer, never wider.
    /// `stop_pct` is a percent from the mark, more than 0 and under 90, as a
    /// decimal string (`"2"` for 2%). The agent is woken to move it at once.
    /// Needs a `trade` key.
    pub async fn tighten_perp_stop(&self, agent_id: &str, stop_pct: &str) -> Result<PerpOwnerAnswer> {
        self.post(
            &format!("/v1/perp-agents/{}/stop", seg(agent_id)),
            Some(&serde_json::json!({ "stopPct": stop_pct })),
            self.timeout,
        )
        .await
    }

    /// `POST /v1/perp-agents/{id}/exit`. Close, settle and withdraw.
    ///
    /// MOVES REAL FUNDS. `confirm` must be true, or [`Error::InvalidArgument`]
    /// and nothing is sent. The agent is paused first (its stop and
    /// Liquidation Guard keep running) and woken at once; over its next ticks
    /// it closes what is open, settles, takes the exit fee only if it ever
    /// traded, and withdraws the rest to the withdrawal address proven in its
    /// authorization, or as USDC to the owner's Solana wallet when the
    /// authorization names a Solana payout (`solana_payout`); no other
    /// address can be named. Returns at once: read
    /// [`Client::perp_agent`]. Needs a `trade` key. Takes the fund timeout.
    pub async fn exit_perp_agent(&self, agent_id: &str, confirm: bool) -> Result<PerpExit> {
        if !confirm {
            return Err(Error::InvalidArgument("confirm must be true to close and withdraw. Nothing was sent.".into()));
        }
        self.post(
            &format!("/v1/perp-agents/{}/exit", seg(agent_id)),
            Some(&serde_json::json!({ "confirm": true })),
            self.fund_timeout,
        )
        .await
    }

    // -- 0.21.0: Solana funding and payouts, rules, cards, the hedge -------

    /// `POST /perp-agents/{id}/fund/solana/prepare`. One UNSIGNED Solana
    /// transaction that deposits `asset` (`SOL` or `USDC`) into the agent's
    /// own Hyperliquid account as USDC, through Relay.
    ///
    /// `amount` is in the asset, as typed (`"2.5"`). The server refuses,
    /// before anything is signed, what it can know will fail: the wallet's
    /// balance (0.01 SOL stays for fees), an agent that is exiting or whose
    /// authorization lapsed, a practice or testnet agent, another deposit in
    /// flight, and the limits in [`PerpAgent::sol_funding`](crate::PerpAgent).
    /// The transaction is simulated against live state before it is returned.
    /// Sign it with the owner's Solana wallet WITHOUT sending it, then call
    /// [`Client::perp_sol_fund_submit`].
    ///
    /// A WALLET SESSION ROUTE: `session` is the owner's signed-in session
    /// token (`POST /auth/nonce` then `/auth/verify`); the client's API key is
    /// never sent here, and the server refuses a key. Answers 404 where
    /// funding from Solana is switched off.
    pub async fn perp_sol_fund_prepare(&self, session: &str, agent_id: &str, asset: &str, amount: &str) -> Result<PerpSolFundingQuote> {
        let body = serde_json::json!({ "asset": asset, "amount": amount });
        self.session_post(session, &format!("/perp-agents/{}/fund/solana/prepare", seg(agent_id)), &body, self.timeout).await
    }

    /// `POST /perp-agents/{id}/fund/solana/submit`. Send the deposit the
    /// owner's wallet signed, once. `signed_transaction` is base64 and must
    /// carry the prepared instructions unchanged and in order, with the
    /// owner's signature (a wallet may add its own compute budget or
    /// assertions). A second submit of the same deposit is refused. `status`
    /// `unknown` means the chain decides: read [`Client::perp_sol_fundings`],
    /// never submit again. A wallet session route.
    pub async fn perp_sol_fund_submit(&self, session: &str, agent_id: &str, funding_id: &str, signed_transaction: &str) -> Result<PerpSolFundingSent> {
        let body = serde_json::json!({ "fundingId": funding_id, "signedTransaction": signed_transaction });
        self.session_post(session, &format!("/perp-agents/{}/fund/solana/submit", seg(agent_id)), &body, self.fund_timeout).await
    }

    /// `GET /perp-agents/{id}/fund/solana`. Every deposit from a Solana
    /// wallet into this agent, unsettled ones read first, each with its
    /// status, sentence and links. A wallet session route.
    pub async fn perp_sol_fundings(&self, session: &str, agent_id: &str) -> Result<Vec<PerpSolDeposit>> {
        self.session_get(session, &format!("/perp-agents/{}/fund/solana", seg(agent_id))).await
    }

    /// `GET /perp-agents/{id}/payouts/solana`. Every withdrawal this agent
    /// paid as USDC to the owner's Solana wallet through Circle, with its
    /// delivery read from the Solana side (`mint_tx` once delivered). The
    /// same payout is on its withdrawal in [`Client::perp_agent_ledger`]
    /// (`solana_payout`). A wallet session route.
    pub async fn perp_sol_payouts(&self, session: &str, agent_id: &str) -> Result<Vec<PerpSolPayout>> {
        self.session_get(session, &format!("/perp-agents/{}/payouts/solana", seg(agent_id))).await
    }

    /// `GET /v1/perp-agents/{id}/rules`. The agent's custom rule set, whether
    /// rules can be set on it, its direction and largest position. Custom
    /// rules for Perpetuals agents are switched off for accounts until Ponk
    /// turns them on; `enabled` says so.
    pub async fn perp_agent_rules(&self, agent_id: &str) -> Result<PerpRules> {
        self.get(&format!("/v1/perp-agents/{}/rules", seg(agent_id))).await
    }

    /// `PUT /v1/perp-agents/{id}/rules`. Set the agent's custom rule set, or
    /// remove it with `None`.
    ///
    /// A rule set is `{"rules": [...], "guards": {...}}`: 1 to 12 rules, each
    /// `{"if": {"all" | "any": [1 to 6 leaves]}, "then": action}`, first match
    /// wins, an absent metric is false. A leaf is `{"metric", "op", "value"}`
    /// with `op` one of `gt`, `gte`, `lt`, `lte`, `eq`; metrics are
    /// `mark_price`, `move_1h_pct`, `move_4h_pct`, `move_24h_pct`,
    /// `funding_hourly_bps`, `realized_vol_bps`, `upnl_usd`, `roi_pct`,
    /// `position` (`flat`, `long`, `short`, `eq` only), `position_age_secs`,
    /// `hour_utc` and `secs_since_last_action`. Actions are `open` (`side`,
    /// `size_usd`), `add` (`size_usd`), `reduce` (`fraction` 0.1 to 0.9),
    /// `close`, `tighten_stop` (`stop_pct`) and `pause`. `guards` holds
    /// `cooldown_secs` (60 or more, default 900) and `max_actions_per_day` (1
    /// to 48, default 12). Every action goes through the signed mandate, the
    /// risk checks and Liquidation Guard; a stop only ever tightens. A hedge
    /// takes no rules, and an agent trading `both` sides keeps at least one
    /// `open` rule. Needs a `trade` key. Answers 404 while rules are switched
    /// off for accounts.
    pub async fn set_perp_agent_rules(&self, agent_id: &str, rules: Option<&serde_json::Value>) -> Result<RulesSaved> {
        let body = serde_json::json!({ "rules": rules });
        self.put_json(&format!("/v1/perp-agents/{}/rules", seg(agent_id)), &body).await
    }

    /// `POST /v1/custom-rules/validate`. A rule set checked exactly as create
    /// and update check it, creating nothing. `target` is `perps` (checked
    /// against `direction`, default `both`, and `max_position_usd` when given)
    /// or `orders` (an order rule's config, checked against the key's own
    /// wallet). A refused set is an `Err` naming the field; a target that is
    /// switched off answers 404.
    pub async fn validate_custom_rules(
        &self,
        target: &str,
        config: &serde_json::Value,
        direction: Option<&str>,
        max_position_usd: Option<f64>,
    ) -> Result<RulesCheck> {
        if !crate::perpetuals::RULE_TARGETS.contains(&target) {
            return Err(Error::InvalidArgument("target is perps or orders. Nothing was sent.".into()));
        }
        let mut body = serde_json::json!({ "target": target, "config": config });
        if let Some(d) = direction {
            body["direction"] = serde_json::json!(d);
        }
        if let Some(m) = max_position_usd {
            body["maxPositionUsd"] = serde_json::json!(m);
        }
        self.post("/v1/custom-rules/validate", Some(&body), self.timeout).await
    }

    /// `GET /v1/order-rules`. The account's Jupiter order rules, each with
    /// its last 5 prepared links. An order rule never places an order: when
    /// its condition holds the server prepares the orders it names and
    /// notifies the owner with a link that signs exactly those, in their own
    /// wallet, before it expires. Switched off for accounts until Ponk turns
    /// it on (404).
    pub async fn order_rules(&self) -> Result<OrderRules> {
        self.get("/v1/order-rules").await
    }

    /// `POST /v1/order-rules`. A new order rule: `name` (1 to 80 characters)
    /// and `config`, `{"watch": mint, "if": {...}, "then": {"action":
    /// "place", "orders": [...]} | {"action": "cancel", ...}, "guards":
    /// {"cooldown_secs", "max_fires", "link_ttl_secs"}}`. The metrics on the
    /// watched mint are `price_usd`, `change_5m_pct`, `change_1h_pct`,
    /// `change_24h_pct`, `mcap_usd` and `hour_utc`; the orders take the
    /// shapes [`Client::plan_orders`] takes. The wallet is the key's own.
    /// Needs a `trade` key.
    pub async fn create_order_rule(&self, name: &str, config: &serde_json::Value) -> Result<OrderRule> {
        let body = serde_json::json!({ "name": name, "config": config });
        self.post("/v1/order-rules", Some(&body), self.timeout).await
    }

    /// `PUT /v1/order-rules/{id}`. Rename it, replace its config, or set
    /// `status` to `active` or `paused`. Needs a `trade` key.
    pub async fn update_order_rule(
        &self,
        rule_id: &str,
        name: Option<&str>,
        config: Option<&serde_json::Value>,
        status: Option<&str>,
    ) -> Result<OrderRule> {
        if let Some(s) = status {
            if s != "active" && s != "paused" {
                return Err(Error::InvalidArgument("status is active or paused. Nothing was sent.".into()));
            }
        }
        let mut body = serde_json::Map::new();
        if let Some(n) = name {
            body.insert("name".into(), serde_json::json!(n));
        }
        if let Some(c) = config {
            body.insert("config".into(), c.clone());
        }
        if let Some(s) = status {
            body.insert("status".into(), serde_json::json!(s));
        }
        self.put_json(&format!("/v1/order-rules/{}", seg(rule_id)), &serde_json::Value::Object(body)).await
    }

    /// `DELETE /v1/order-rules/{id}`. Needs a `trade` key.
    pub async fn delete_order_rule(&self, rule_id: &str) -> Result<serde_json::Value> {
        self.delete(&format!("/v1/order-rules/{}", seg(rule_id))).await
    }

    /// `POST /v1/agents/hedge/preview`. NOT ENABLED FOR ACCOUNTS YET: the
    /// hedged LP agent is built and switched off, and every hedge route
    /// answers 404 until Ponk turns it on.
    ///
    /// What a short of the LP's volatile token on Hyperliquid would open now,
    /// for an existing LP agent or a pool. Offered on Meteora DLMM, Orca and
    /// Raydium pools and on EVM pools. Creates nothing.
    pub async fn hedge_preview(&self, request: &HedgePreviewRequest) -> Result<HedgePreview> {
        self.post("/v1/agents/hedge/preview", Some(request), self.timeout).await
    }

    /// `GET /v1/agents/{id}/hedge`. NOT ENABLED FOR ACCOUNTS YET (404 until
    /// Ponk turns the hedged LP agent on). The LP agent's hedge: the link,
    /// the exposure, the target, what is left unhedged and the hedge's own
    /// result.
    pub async fn hedge(&self, agent_id: &str) -> Result<Hedge> {
        self.get(&format!("/v1/agents/{}/hedge", seg(agent_id))).await
    }

    /// `PUT /v1/agents/{id}/hedge`. NOT ENABLED FOR ACCOUNTS YET (404 until
    /// Ponk turns the hedged LP agent on). Turns the LP agent's hedge on,
    /// which creates its Perpetuals agent (`created`), or changes its
    /// settings. No money moves here: the hedge agent is authorized and
    /// funded like any Perpetuals agent. Needs a `trade` key.
    pub async fn set_hedge(&self, agent_id: &str, settings: &HedgeSettings) -> Result<HedgeSet> {
        self.put_json(&format!("/v1/agents/{}/hedge", seg(agent_id)), settings).await
    }

    /// `DELETE /v1/agents/{id}/hedge`. NOT ENABLED FOR ACCOUNTS YET (404
    /// until Ponk turns the hedged LP agent on). The short closes on the
    /// hedge's next tick; its funds stay on the hedge account until they are
    /// withdrawn. Needs a `trade` key.
    pub async fn hedge_off(&self, agent_id: &str) -> Result<HedgeSet> {
        self.delete(&format!("/v1/agents/{}/hedge", seg(agent_id))).await
    }

    /// `GET /agents/{id}/exit-fee`. What an exit or a withdrawal of this LP
    /// agent is charged, with the owner's $PONK tier (`ponk_tier`), for the
    /// confirm step. Read-only. A wallet session route.
    pub async fn exit_fee(&self, session: &str, agent_id: &str) -> Result<ExitFeeQuote> {
        self.session_get(session, &format!("/agents/{}/exit-fee", seg(agent_id))).await
    }

    /// `GET /agents/{id}/exit-card`. The P&L card of the agent's latest exit,
    /// the card the app opens once after every close; an `Err` with status
    /// 404 before the first exit. A Perpetuals agent answers its closing card
    /// here instead: read it with [`Client::perp_agent_exit_card`]. A wallet
    /// session route.
    pub async fn agent_exit_card(&self, session: &str, agent_id: &str) -> Result<ExitSnapshot> {
        self.session_get(session, &format!("/agents/{}/exit-card", seg(agent_id))).await
    }

    /// `GET /positions/close-card/{signature}`. The closing card of a
    /// position closed from the owner's own wallet, by the close
    /// transaction's signature; 404 for a signature this account did not
    /// report closing. A wallet session route.
    pub async fn position_close_card(&self, session: &str, signature: &str) -> Result<PositionCloseCard> {
        self.session_get(session, &format!("/positions/close-card/{}", seg(signature))).await
    }

    /// `POST /copilot/perp/plans`. Plan a fleet of Perpetuals agents from one
    /// sentence, for example `"put $2,000 across 4 Perpetuals agents, long
    /// BTC and ETH, short SOL and HYPE, 3x"`.
    ///
    /// A closed deterministic grammar, no language model. Missing fields take
    /// stated defaults, named in `echo`; anything ambiguous is refused with
    /// one sentence in `refusal`. Every leg goes through the preview's gates
    /// on live prices; a leg that fails says why and the rest can still
    /// start. Creates nothing. Plans last 15 minutes. Planning needs no key,
    /// but only a plan made with one can be started.
    pub async fn copilot_perp_plan(&self, text: &str, practice: bool) -> Result<PerpFleetPlan> {
        let body = if practice {
            serde_json::json!({ "text": text, "practice": true })
        } else {
            serde_json::json!({ "text": text })
        };
        self.post("/copilot/perp/plans", Some(&body), self.timeout).await
    }

    /// `GET /copilot/perp/plans/{id}`. The same plan again (15 minutes).
    pub async fn copilot_perp_get_plan(&self, plan_id: &str) -> Result<PerpFleetPlan> {
        self.get(&format!("/copilot/perp/plans/{}", seg(plan_id))).await
    }

    /// `POST /copilot/perp/plans/{id}/start`. Start the plan as one fleet.
    ///
    /// MOVES NO MONEY. One agent per planned leg, every gate run again on
    /// fresh prices; the plan comes back `started` with `fleet_id`, `agents`
    /// and `sign_url`, the fleet page where each agent is authorized with its
    /// own signature and funded with its own transfer. Starts at most once.
    /// A leg with `needs_confirmation` (above 10x, or the stop-room warning)
    /// needs its agent's name typed by the user after the leg's
    /// `confirmation_warnings`: use [`Client::copilot_perp_start_confirmed`]; without it the
    /// start answers 422 naming the leg and nothing is made. Needs a `trade`
    /// key. Takes the fund timeout.
    pub async fn copilot_perp_start(&self, plan_id: &str) -> Result<PerpFleetPlan> {
        self.copilot_perp_start_confirmed(plan_id, &std::collections::BTreeMap::new()).await
    }

    /// [`Client::copilot_perp_start`] with `confirmations`, leg index to the
    /// agent's name as the user typed it after the leg's
    /// `confirmation_warnings`, one per leg with `needs_confirmation`.
    /// The name is the leg's `name` as the plan prints it, market, side and
    /// leverage: `{0: "BTC Long 20x"}`.
    pub async fn copilot_perp_start_confirmed(
        &self,
        plan_id: &str,
        confirmations: &std::collections::BTreeMap<usize, String>,
    ) -> Result<PerpFleetPlan> {
        let path = format!("/copilot/perp/plans/{}/start", seg(plan_id));
        if confirmations.is_empty() {
            return self.post(&path, None::<&()>, self.fund_timeout).await;
        }
        let by_leg: std::collections::BTreeMap<String, &String> =
            confirmations.iter().map(|(i, name)| (i.to_string(), name)).collect();
        let body = serde_json::json!({ "confirmations": by_leg });
        self.post(&path, Some(&body), self.fund_timeout).await
    }

    // -- agents: exit with to-SOL, mandates, copy (0.9.0/0.10.0) -------------

    /// `POST /v1/agents/{id}/exit`. The full stop, with the exit-to-SOL choice.
    ///
    /// Like [`exit`], but `to_sol` sets whether the closed position's leftover
    /// tokens are swapped to SOL before the sweep (a ponk fee on the swapped
    /// amount). `Some(false)` sends them as they are, no swap, no fee; `None`
    /// lets the agent's own `exit_to_sol` setting decide (default true). Read
    /// the result like [`exit`]: a mandate denial is a 200 with a failed status
    /// and no signature, not an `Err`. Takes the fund timeout.
    ///
    /// ON AN EVM AGENT the exit stops the agent, unstakes and removes the
    /// whole position, unwraps, and sweeps every token and the gas coin to
    /// the mandate's proven withdrawal address on the same chain; `to_sol` is
    /// ignored. The answer carries the real amounts this call sent
    /// (`amount_wei`, `received`, `tx_hashes`) and `status`. An exit that
    /// does not finish in the call answers 422 with the sentence, or `status`
    /// `incomplete`, and the agent keeps running the exit by itself until
    /// everything has left its wallet; calling again is safe and never pays
    /// twice. It works under an expired mandate too.
    ///
    /// [`exit`]: Client::exit
    pub async fn exit_agent(&self, agent_id: &str, to_sol: Option<bool>) -> Result<Withdrawal> {
        let body = match to_sol {
            Some(b) => serde_json::json!({ "to_sol": b }),
            None => serde_json::json!({}),
        };
        self.post(
            &format!("/v1/agents/{}/exit", seg(agent_id)),
            Some(&body),
            self.fund_timeout,
        )
        .await
    }

    /// `GET /v1/agents/mandates`. Every autonomous agent's mandate, the ones
    /// that need renewing first. Reads only: a mandate is never extended
    /// without your wallet's signature.
    pub async fn mandates(&self) -> Result<Mandates> {
        self.get("/v1/agents/mandates").await
    }

    /// `GET /v1/agents/{id}/exit-to-sol`. Whether this agent's exits swap
    /// leftover tokens to SOL (default true).
    pub async fn get_exit_to_sol(&self, agent_id: &str) -> Result<ExitToSol> {
        self.get(&format!("/v1/agents/{}/exit-to-sol", seg(agent_id))).await
    }

    /// `POST /v1/agents/{id}/exit-to-sol`. Turn the exit-to-SOL swap on or off.
    ///
    /// Automatic exits (take-profit, stop-loss, price stop, drawdown kill,
    /// bleed exit, custom kill rule, Degen Mode) honour it; a manual exit that
    /// does not pass `to_sol` uses it. Moves no funds. Needs a `trade` key.
    pub async fn set_exit_to_sol(&self, agent_id: &str, exit_to_sol: bool) -> Result<ExitToSol> {
        self.post(
            &format!("/v1/agents/{}/exit-to-sol", seg(agent_id)),
            Some(&serde_json::json!({ "exit_to_sol": exit_to_sol })),
            self.timeout,
        )
        .await
    }

    /// Copy a shared agent: [`create_agent`] from its public `copy` block.
    ///
    /// Reads the agent with [`public_agent`] first, then creates one that is
    /// yours, on your wallet, with the same venue, pool, strategy and config;
    /// nothing of the owner's is shared. `config_overrides`, when set, is
    /// merged over the copied config (for example a narrower range). `dry_run`
    /// is required, as in [`create_agent`]. 422 when the agent carries no copy
    /// block to start from.
    ///
    /// [`create_agent`]: Client::create_agent
    /// [`public_agent`]: Client::public_agent
    pub async fn copy_agent(
        &self,
        slug: &str,
        name: &str,
        wallet_address: &str,
        dry_run: bool,
        config_overrides: Option<&serde_json::Value>,
    ) -> Result<Agent> {
        let source = self.public_agent(slug).await?;
        let mut new_agent = source.copy.to_new_agent(name, wallet_address).ok_or_else(|| {
            Error::Api(ApiError {
                status: 422,
                code: "no_copy_block".to_string(),
                message: "that agent carries no copy block to start from".to_string(),
                request_id: None,
                body: None,
            })
        })?;
        if let Some(overrides) = config_overrides.and_then(|v| v.as_object()) {
            if let Some(config) = new_agent.config.as_object_mut() {
                for (k, v) in overrides {
                    config.insert(k.clone(), v.clone());
                }
            }
        }
        new_agent.dry_run = Some(dry_run);
        self.create_agent(&new_agent).await
    }

    // -- orders: sign-in and place in one call (0.7.0) -----------------------

    /// Challenge, sign and verify in one call.
    ///
    /// `sign_message` takes Jupiter's challenge text and returns the wallet's
    /// base58 ed25519 signature of its UTF-8 bytes. Your code signs; this
    /// client never sees a key. Check the text says it authenticates the wallet
    /// you expect before signing.
    pub async fn orders_sign_in<F>(&self, sign_message: F) -> Result<JupiterSession>
    where
        F: FnOnce(&str) -> String,
    {
        let challenge = self.orders_challenge("message").await?;
        let text = challenge.challenge.ok_or_else(|| {
            Error::Api(ApiError {
                status: 422,
                code: "no_challenge".to_string(),
                message: "Jupiter sent no challenge text".to_string(),
                request_id: None,
                body: None,
            })
        })?;
        self.orders_verify_message(&sign_message(&text)).await
    }

    /// Craft the deposit, have your code sign it, create the order.
    ///
    /// `family` is `price` or `dca`. `body` is the create body WITHOUT the
    /// deposit fields (see [`create_price_order`] / [`create_dca_order`]);
    /// `inputAmount`, `inputMint`, `outputMint` and, for a price order,
    /// `orderType` are read from it for the craft. `sign_transaction` takes the
    /// UNSIGNED base64 deposit and returns it signed, base64. The crafted
    /// amount and mint are checked against `body` before your signer is called,
    /// so a mismatch refuses with code `deposit_mismatch` and nothing is
    /// signed.
    ///
    /// [`create_price_order`]: Client::create_price_order
    /// [`create_dca_order`]: Client::create_dca_order
    pub async fn place_order<F>(
        &self,
        jupiter_session: &str,
        family: &str,
        body: &serde_json::Value,
        sign_transaction: F,
    ) -> Result<OrderCreated>
    where
        F: FnOnce(&str) -> String,
    {
        if family != "price" && family != "dca" {
            return Err(Error::Api(ApiError {
                status: 422,
                code: "bad_order_family".to_string(),
                message: "family must be 'price' or 'dca'".to_string(),
                request_id: None,
                body: None,
            }));
        }
        let input_mint = json_str(body, "inputMint");
        let output_mint = json_str(body, "outputMint");
        let input_amount = json_str(body, "inputAmount");
        let amount: u64 = input_amount.parse().map_err(|_| {
            Error::Api(ApiError {
                status: 422,
                code: "bad_order_amount".to_string(),
                message: "inputAmount must be base units as a string".to_string(),
                request_id: None,
                body: None,
            })
        })?;
        let sub = if family == "price" {
            match body.get("orderType") {
                Some(serde_json::Value::String(s)) => Some(s.clone()),
                _ => None,
            }
        } else {
            None
        };
        let craft = self
            .craft_order_deposit(
                jupiter_session,
                &input_mint,
                &output_mint,
                amount,
                family,
                sub.as_deref(),
            )
            .await?;
        if craft.amount.as_deref() != Some(input_amount.as_str())
            || craft.mint.as_deref() != Some(input_mint.as_str())
        {
            return Err(Error::Api(ApiError {
                status: 422,
                code: "deposit_mismatch".to_string(),
                message: "Jupiter's deposit does not match this order. Nothing was signed."
                    .to_string(),
                request_id: None,
                body: None,
            }));
        }
        let signed = sign_transaction(craft.transaction.as_deref().unwrap_or(""));
        let mut full = body.clone();
        if let Some(obj) = full.as_object_mut() {
            if let Some(id) = craft.request_id {
                obj.insert("depositRequestId".to_string(), serde_json::Value::String(id));
            }
            obj.insert("depositSignedTx".to_string(), serde_json::Value::String(signed));
        }
        if family == "price" {
            self.create_price_order(jupiter_session, &full).await
        } else {
            self.create_dca_order(jupiter_session, &full).await
        }
    }

    // -- privacy (0.10.0) ----------------------------------------------------

    /// `GET /v1/me/privacy`. Since 2026-10-29 every Ponk account is public, so
    /// this answers the public state. Kept for older code.
    pub async fn privacy(&self) -> Result<Privacy> {
        self.get("/v1/me/privacy").await
    }

    /// `PUT /v1/me/privacy`. Every account is public since 2026-10-29: the
    /// server accepts this body, ignores it and answers the public state. Kept
    /// so older code does not break. Needs a `trade` key.
    pub async fn set_privacy(
        &self,
        is_public: bool,
        show_wallet: bool,
        show_usd: bool,
        share_swaps: bool,
        rank_anon: bool,
    ) -> Result<Privacy> {
        let body = serde_json::json!({
            "is_public": is_public,
            "show_wallet": show_wallet,
            "show_usd": show_usd,
            "share_swaps": share_swaps,
            "rank_anon": rank_anon,
        });
        self.put_json("/v1/me/privacy", &body).await
    }

    /// `POST /v1/me/privacy/ack`. The prompt it answered no longer exists; the
    /// server accepts and ignores it and answers the public state. Needs a
    /// `trade` key.
    pub async fn answer_privacy_prompt(&self, keep_public: bool) -> Result<Privacy> {
        self.post(
            "/v1/me/privacy/ack",
            Some(&serde_json::json!({ "keep_public": keep_public })),
            self.timeout,
        )
        .await
    }

    // -- 0.22.0: the Ponkfolio wallet data plane (public, no key) ---------
    //
    // The routes the Ponkfolio wallet itself reads, under `/dex` on the same
    // base URL, answering `{"data": ...}`. They are public: no API key is ever
    // attached to them. THIS CLIENT NEVER SIGNS OR BROADCASTS:
    // [`Client::prepare_swap`] returns transactions for the caller's own
    // wallet to sign and send.

    /// `GET /dex/networks`. Every network the Ponkfolio wallet holds, with
    /// the `chain` id the other wallet calls take, its gas coin and explorer,
    /// and whether Ponk reads balances, quotes a same-chain swap (`router`
    /// `ponk` or `lifi`) and bridges there. Static, the cheap first call.
    pub async fn wallet_networks(&self) -> Result<Vec<WalletNetwork>> {
        self.dex_get("/dex/networks").await
    }

    /// `GET /dex/portfolio?wallets=chain:addr,...`. Balances of up to 40
    /// wallets across chains, priced in USD.
    ///
    /// Each entry is `chain:address`: `solana`, `bitcoin` (one address per
    /// entry) or an EVM network by id, alias or EIP-155 number
    /// ([`Client::wallet_networks`]). A chain Ponk does not read comes back as
    /// an `unsupported` entry in `chains`, never as an error for the request;
    /// a malformed entry is [`Error::InvalidArgument`] before a request, a bad
    /// address a 400. `total_usd` and each `usd_value` are `None` when they
    /// could not be priced, never zero. Rate limited per client (429).
    pub async fn wallet_portfolio<S: AsRef<str>>(&self, wallets: &[S]) -> Result<WalletPortfolio> {
        let entries = wallet_entries(wallets)?;
        self.dex_get(&with_query("/dex/portfolio", &[("wallets", Some(entries.join(",")))])).await
    }

    /// `GET /dex/quote`. Price a swap and store the quote.
    ///
    /// `amount_in` is BASE UNITS of `token_in`; tokens are addresses (mints on
    /// Solana), `native` for a gas coin. Without `to_chain`, a swap on
    /// Solana, Ethereum, Base or Arbitrum is quoted by Ponk's own router; with
    /// `to_chain` (any pair but Solana to Solana), or on any other network,
    /// it is LI.FI's (`engine` `lifi`). `wallet` lets a LI.FI quote carry that
    /// wallet's own transaction and is required from Bitcoin; `to_address` is
    /// the receiver on `to_chain` when it is another kind of chain. Errors:
    /// 404 `token_not_found`, 422 `no_route` or `token_not_tradable`, 503
    /// `upstream_busy`, 502 `upstream_error`.
    pub async fn swap_quote(&self, q: &SwapQuoteRequest) -> Result<SwapQuote> {
        q.check()?;
        self.dex_get(&q.path()).await
    }

    /// `POST /dex/swap/prepare`. The UNSIGNED transaction(s) for a quote.
    ///
    /// Ponk never signs or broadcasts: the caller's own wallet signs what
    /// comes back and sends it. [`PreparedSwap::kind`] is `solana`, `evm`
    /// (`steps` in order, an approval first when needed) or `bitcoin` (a
    /// PSBT). Every predictable failure is refused before anything is handed
    /// back: 422 `risk_rejected` ([`ApiError::details`] carries the checks and
    /// the typed `simulation`), 410 `quote_expired`, 409 `price_moved`, 404
    /// `quote_not_found`. Follow a LI.FI swap with [`Client::swap_status`].
    pub async fn prepare_swap(&self, req: &PrepareSwapRequest) -> Result<PreparedSwap> {
        req.check()?;
        self.dex_post("/dex/swap/prepare", req).await
    }

    /// `GET /dex/swap/status?quoteId&hash`. Where a LI.FI swap is.
    ///
    /// `tx_hash` is the source transaction the wallet sent. `pending` covers
    /// anything LI.FI cannot say yet and never means the funds are lost. A
    /// quote of Ponk's own router answers 404 `quote_not_found`.
    pub async fn swap_status(&self, quote_id: &str, tx_hash: &str) -> Result<SwapStatus> {
        if quote_id.trim().is_empty() || tx_hash.trim().is_empty() {
            return Err(Error::InvalidArgument("quote_id and tx_hash are required. Nothing was sent.".into()));
        }
        self.dex_get(&with_query(
            "/dex/swap/status",
            &[("quoteId", Some(quote_id.to_string())), ("hash", Some(tx_hash.to_string()))],
        ))
        .await
    }

    /// Any GET on the wallet data plane, raw, without the API key: the escape
    /// hatch for a field or route added after this version. `path` starts
    /// with `/dex`. The `{"data": ...}` envelope is returned as sent.
    pub async fn get_dex_json(&self, path: &str) -> Result<serde_json::Value> {
        let request = self.http.get(self.url(path)).timeout(self.timeout);
        self.send_with_auth(request, path, &[], false).await
    }

    // -- 0.22.0: the Payments agent (Ponkfolio agentic commerce) ----------
    //
    // The agent pays in USDC from its own Solana and Base wallets inside
    // limits the owner signed with their wallet, enforced by Ponk's server.
    // A key reads the agent, pays and reads payments. Approving, declining,
    // setting limits and withdrawing need the owner's wallet signature in
    // the Ponkfolio app and are not part of this crate.

    /// `GET /v1/pay/agent`. The account's Payments agent: wallets, balances,
    /// signed limits, this month's spending and the payments waiting for the
    /// owner. `None` when the account has none. A `read` key is enough.
    pub async fn payments_agent(&self) -> Result<Option<PayAgent>> {
        #[derive(serde::Deserialize)]
        struct Wrap {
            #[serde(default)]
            agent: Option<PayAgent>,
        }
        let w: Wrap = self.get("/v1/pay/agent").await?;
        Ok(w.agent)
    }

    /// `POST /v1/pay`. Pay in USDC from the Payments agent. MOVES REAL MONEY.
    ///
    /// `confirm` must be true, or [`Error::InvalidArgument`] and nothing is
    /// sent: a payment inside the owner's limits is sent at once and cannot
    /// be reversed. The request is checked first ([`PayRequest`]): an x402
    /// `url` (https) or `to` with `amount_usd`, the chain read from the
    /// address when not given.
    ///
    /// [`PayResult::status`]: `paid`; `pending_approval` (nothing paid, the
    /// owner approves or declines in the Ponkfolio app: read it again with
    /// [`Client::get_payment`], never resend under a new idempotency key);
    /// `refused`; `failed`; or `unknown` (read it before anything else). Set
    /// an idempotency key so a retry answers the first payment. Needs a
    /// `trade` key. Takes the fund timeout.
    pub async fn pay(&self, req: &PayRequest, confirm: bool) -> Result<PayResult> {
        if !confirm {
            return Err(Error::InvalidArgument(
                "confirm must be true to pay: a payment inside the owner's limits is sent at once and cannot be reversed. Nothing was sent.".into(),
            ));
        }
        let body = req.checked()?;
        self.post("/v1/pay", Some(&body), self.fund_timeout).await
    }

    /// `GET /v1/pay/requests?status&limit`. The Activity log, newest first.
    /// `status` filters (`pending_approval`, `paying`, `paid`, `refused`,
    /// `declined`, `failed`, `unknown`, `expired`); `limit` defaults to 50.
    pub async fn list_payments(&self, status: Option<&str>, limit: Option<u32>) -> Result<Vec<Payment>> {
        #[derive(serde::Deserialize)]
        struct Items {
            #[serde(default)]
            items: Vec<Payment>,
        }
        let path = with_query(
            "/v1/pay/requests",
            &[("status", status.map(str::to_string)), ("limit", Some(limit.unwrap_or(50).to_string()))],
        );
        let items: Items = self.get(&path).await?;
        Ok(items.items)
    }

    /// `GET /v1/pay/requests/{id}`. One payment as it is now: after a
    /// `pending_approval`, whether the owner approved or declined it; after
    /// an `unknown`, how it ended.
    pub async fn get_payment(&self, payment_id: &str) -> Result<Payment> {
        self.get(&format!("/v1/pay/requests/{}", seg(payment_id))).await
    }

    // -- transport ---------------------------------------------------------

    /// A GET on the wallet data plane: no credential, `data` unwrapped.
    async fn dex_get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let request = self.http.get(self.url(path)).timeout(self.timeout);
        let envelope: DexData<T> = self.send_with_auth(request, path, &[], false).await?;
        Ok(envelope.data)
    }

    /// A POST on the wallet data plane: no credential, `data` unwrapped.
    async fn dex_post<B: Serialize + ?Sized, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T> {
        let request = self.http.post(self.url(path)).timeout(self.timeout).json(body);
        let envelope: DexData<T> = self.send_with_auth(request, path, &[], false).await?;
        Ok(envelope.data)
    }

    /// A GET on a wallet session route: the session is the bearer and the
    /// API key is never sent (the server refuses a key there).
    async fn session_get<T: DeserializeOwned>(&self, session: &str, path: &str) -> Result<T> {
        if session.trim().is_empty() {
            return Err(Error::InvalidArgument(format!("GET {path} needs a wallet session token. Nothing was sent.")));
        }
        let request = self.http.get(self.url(path)).timeout(self.timeout).bearer_auth(session);
        self.send_with_auth(request, path, &[], false).await
    }

    /// A POST on a wallet session route, as [`Client::session_get`].
    async fn session_post<B: Serialize + ?Sized, T: DeserializeOwned>(&self, session: &str, path: &str, body: &B, timeout: Duration) -> Result<T> {
        if session.trim().is_empty() {
            return Err(Error::InvalidArgument(format!("POST {path} needs a wallet session token. Nothing was sent.")));
        }
        let request = self.http.post(self.url(path)).timeout(timeout).bearer_auth(session).json(body);
        self.send_with_auth(request, path, &[], false).await
    }

    async fn put_json<B: Serialize + ?Sized, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T> {
        let request = self.http.put(self.url(path)).timeout(self.timeout).json(body);
        self.send(request, path, &[]).await
    }

    async fn patch_json<B: Serialize + ?Sized, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T> {
        let request = self.http.patch(self.url(path)).timeout(self.timeout).json(body);
        self.send(request, path, &[]).await
    }

    /// A POST that carries the caller's Jupiter session in
    /// `X-Jupiter-Session`. The token is used for this one request only.
    async fn post_jupiter<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        jupiter_session: &str,
        body: Option<&B>,
        timeout: Duration,
    ) -> Result<T> {
        let request = self
            .http
            .post(self.url(path))
            .timeout(timeout)
            .header(JUPITER_SESSION_HEADER, jupiter_session);
        let request = match body {
            Some(b) => request.json(b),
            None => request.json(&serde_json::json!({})),
        };
        self.send(request, path, &[]).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let request = self.http.get(self.url(path)).timeout(self.timeout);
        self.send(request, path, &[]).await
    }

    /// A GET against the web app origin rather than the API. The key is never
    /// attached: these boards are public, and when the two origins differ the
    /// key must not cross to the second one.
    async fn get_web<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let request = self
            .http
            .get(format!("{}{}", self.web_url, path))
            .timeout(self.timeout);
        self.send_with_auth(request, path, &[], false).await
    }

    async fn delete<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let request = self.http.delete(self.url(path)).timeout(self.timeout);
        self.send(request, path, &[]).await
    }

    async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: Option<&B>,
        timeout: Duration,
    ) -> Result<T> {
        let mut request = self.http.post(self.url(path)).timeout(timeout);
        // An empty POST still sends a JSON object, so the server's extractor
        // sees the content type it expects.
        request = match body {
            Some(b) => request.json(b),
            None => request.json(&serde_json::json!({})),
        };
        self.send(request, path, &[]).await
    }

    /// `body_statuses` lists non-2xx statuses whose body is a result rather
    /// than a failure, such as the 503 a degraded `/health` answers with. One
    /// of those still fails when the body IS the error envelope.
    async fn send<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
        path: &str,
        body_statuses: &[u16],
    ) -> Result<T> {
        self.send_with_auth(request, path, body_statuses, true).await
    }

    async fn send_with_auth<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
        path: &str,
        body_statuses: &[u16],
        with_key: bool,
    ) -> Result<T> {
        let mut request = request.header(reqwest::header::ACCEPT, "application/json");
        if with_key {
            if let Some(key) = &self.api_key {
                request = request.bearer_auth(key);
            }
        }
        let response = request.send().await?;
        let status = response.status();
        let body = response.text().await?;
        if !status.is_success() {
            let body_is_the_result =
                body_statuses.contains(&status.as_u16()) && !crate::error::is_envelope(&body);
            if !body_is_the_result {
                return Err(Error::Api(ApiError::from_body(status.as_u16(), Some(body))));
            }
        }
        // A 204 has no body. Decode it as JSON null, so a `()` or `Option`
        // result reads it as "nothing", not as a decode failure.
        let body = if body.trim().is_empty() { "null".to_string() } else { body };
        serde_json::from_str(&body).map_err(|e| Error::Decode {
            path: path.to_string(),
            message: e.to_string(),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }
}

/// The `/exits` body. An absent block is omitted rather than sent as null,
/// because the server reads `null` there as "no patch" but a reader of the
/// wire would not.
fn exits_body(
    tp_sl: Option<&serde_json::Value>,
    automation: Option<&serde_json::Value>,
) -> serde_json::Value {
    let mut body = serde_json::Map::new();
    if let Some(t) = tp_sl {
        body.insert("tp_sl".into(), t.clone());
    }
    if let Some(a) = automation {
        body.insert("automation".into(), a.clone());
    }
    serde_json::Value::Object(body)
}

/// The `/auto-compound` body. Unset floors are omitted, never sent as 0.
fn auto_compound_body(
    auto_compound: bool,
    min_claimable_base_units: Option<u64>,
    min_claimable_usd: Option<f64>,
) -> serde_json::Value {
    let mut body = serde_json::Map::new();
    body.insert("auto_compound".into(), auto_compound.into());
    if let Some(n) = min_claimable_base_units {
        body.insert("compound_min_claimable_base_units".into(), n.into());
    }
    if let Some(u) = min_claimable_usd {
        body.insert("compound_min_claimable_usd".into(), u.into());
    }
    serde_json::Value::Object(body)
}

/// The `/public-link` body. `show_onchain` is omitted when unset, so the link
/// keeps what it has.
fn share_body(hide_usd: bool, show_onchain: Option<bool>) -> serde_json::Value {
    let mut body = serde_json::Map::new();
    body.insert("hide_usd".into(), hide_usd.into());
    if let Some(on) = show_onchain {
        body.insert("show_onchain".into(), on.into());
    }
    serde_json::Value::Object(body)
}

/// `path` plus the set query parameters, each value percent-encoded.
fn pool_history_path(prefix: &str, dex: &str, address: &str, resolution: Option<&str>, buckets: Option<u32>) -> String {
    with_query(
        &format!("{prefix}/{}/{}/history", seg(dex), seg(address)),
        &[
            ("resolution", resolution.map(str::to_string)),
            ("buckets", buckets.map(|b| b.to_string())),
        ],
    )
}

fn evm_board_path(prefix: &str, chain: &str, venue: Option<&str>) -> String {
    with_query(
        &format!("{prefix}/{}/board", seg(chain)),
        &[("venue", venue.map(str::to_string))],
    )
}

fn evm_open_cost_path(prefix: &str, chain: &str, dex: &str, pool: Option<&str>, stake: Option<bool>) -> String {
    with_query(
        &format!("{prefix}/{}/open-cost", seg(chain)),
        &[
            ("dex", Some(dex.to_string())),
            ("pool", pool.map(str::to_string)),
            ("stake", stake.map(|s| s.to_string())),
        ],
    )
}

/// The plan sentence with a shape and a side appended in the grammar's own
/// words. The sentence goes as written when neither is given.
pub(crate) fn evm_plan_sentence(text: &str, shape: Option<&str>, one_sided: Option<&str>) -> Result<String> {
    if shape.is_none() && one_sided.is_none() {
        return Ok(text.to_string());
    }
    let mut out = text.trim_end().trim_end_matches('.').to_string();
    if let Some(shape) = shape {
        let word = match shape {
            "spot" => "spot",
            "curve" => "curve",
            "bid_ask" => "bid-ask",
            other => {
                return Err(Error::InvalidArgument(format!(
                    "shape is one of {}, got '{other}'",
                    crate::evm::PLAN_SHAPES.join(", ")
                )))
            }
        };
        out.push_str(&format!(", {word} shape"));
    }
    if let Some(side) = one_sided {
        if !crate::evm::ONE_SIDED.contains(&side) {
            return Err(Error::InvalidArgument(format!("one_sided is below or above, got '{side}'")));
        }
        out.push_str(&format!(", one sided {side}"));
    }
    Ok(out)
}

/// Every parameter of the EVM open-cost quote. `dex` is required; the rest
/// are optional. The shape fields are read where shapes are switched on.
#[derive(Debug, Clone, Default)]
pub struct OpenCostQuery {
    /// The venue id.
    pub dex: String,
    /// The pool id, checked against the venue and chain.
    pub pool: Option<String>,
    /// The server defaults to true where the venue has a farm.
    pub stake: Option<bool>,
    /// A shape to quote: one of [`crate::evm::SHAPES`].
    pub shape: Option<String>,
    /// The range count asked: `"auto"` or 1 to 7.
    pub ranges: Option<String>,
    /// The deposit in dollars.
    pub amount_usd: Option<f64>,
    /// PERCENT either side of the price, 1 to 50 (server default 5).
    pub range_pct: Option<f64>,
    /// `below` or `above` for a one-sided band.
    pub side: Option<String>,
    /// An existing position's width in ticks.
    pub width_ticks: Option<u32>,
    /// One of your agents: the quote is sized to its live position.
    pub agent: Option<String>,
}

impl OpenCostQuery {
    /// A quote for `dex` with nothing else set.
    pub fn new(dex: impl Into<String>) -> Self {
        Self { dex: dex.into(), ..Self::default() }
    }

    fn path(&self, prefix: &str, chain: &str) -> String {
        with_query(
            &format!("{prefix}/{}/open-cost", seg(chain)),
            &[
                ("dex", Some(self.dex.clone())),
                ("pool", self.pool.clone()),
                ("stake", self.stake.map(|s| s.to_string())),
                ("shape", self.shape.clone()),
                ("ranges", self.ranges.clone()),
                ("amount_usd", self.amount_usd.map(|v| v.to_string())),
                ("range_pct", self.range_pct.map(|v| v.to_string())),
                ("side", self.side.clone()),
                ("width_ticks", self.width_ticks.map(|v| v.to_string())),
                ("agent", self.agent.clone()),
            ],
        )
    }
}

fn with_query(path: &str, params: &[(&str, Option<String>)]) -> String {
    let set: Vec<String> = params
        .iter()
        .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}={}", seg(v))))
        .collect();
    if set.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", set.join("&"))
    }
}

/// Most `chain:address` entries one portfolio read may name.
pub const MAX_PORTFOLIO_WALLETS: usize = 40;

fn wallet_entries<S: AsRef<str>>(wallets: &[S]) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(wallets.len());
    for w in wallets {
        let w = w.as_ref();
        let (chain, address) = w.split_once(':').unwrap_or(("", ""));
        let (chain, address) = (chain.trim(), address.trim());
        if chain.is_empty() || address.is_empty() || w.contains(',') {
            return Err(Error::InvalidArgument(format!(
                "invalid wallet entry '{w}', expected chain:address. Nothing was sent."
            )));
        }
        out.push(format!("{chain}:{address}"));
    }
    if out.is_empty() {
        return Err(Error::InvalidArgument("wallets must name at least one chain:address. Nothing was sent.".into()));
    }
    if out.len() > MAX_PORTFOLIO_WALLETS {
        return Err(Error::InvalidArgument(format!(
            "at most {MAX_PORTFOLIO_WALLETS} wallet entries per request. Nothing was sent."
        )));
    }
    Ok(out)
}

/// The parameters of [`Client::swap_quote`]. `chain`, `token_in`,
/// `token_out` and `amount_in` (BASE UNITS) are required.
#[derive(Debug, Clone, Default)]
pub struct SwapQuoteRequest {
    /// The chain the input is spent on ([`Client::wallet_networks`]).
    pub chain: String,
    /// The input token's address, or `native`.
    pub token_in: String,
    /// The output token's address on `to_chain` (or `chain`), or `native`.
    pub token_out: String,
    /// Base units of `token_in`, a positive integer string.
    pub amount_in: String,
    /// 0 to 10000; the server default is 50.
    pub slippage_bps: Option<u16>,
    /// The chain the output is received on: a LI.FI quote.
    pub to_chain: Option<String>,
    /// The paying wallet. Required to quote from Bitcoin.
    pub wallet: Option<String>,
    /// The receiver on `to_chain` when it is another kind of chain.
    pub to_address: Option<String>,
}

impl SwapQuoteRequest {
    /// A same-chain quote with nothing else set.
    pub fn new(
        chain: impl Into<String>,
        token_in: impl Into<String>,
        token_out: impl Into<String>,
        amount_in: impl Into<String>,
    ) -> Self {
        Self {
            chain: chain.into(),
            token_in: token_in.into(),
            token_out: token_out.into(),
            amount_in: amount_in.into(),
            ..Self::default()
        }
    }

    fn check(&self) -> Result<()> {
        if self.amount_in.is_empty() || !self.amount_in.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::InvalidArgument(
                "amount_in is base units of token_in, a positive integer. Nothing was sent.".into(),
            ));
        }
        if self.chain.trim().is_empty() || self.token_in.trim().is_empty() || self.token_out.trim().is_empty() {
            return Err(Error::InvalidArgument("chain, token_in and token_out are required. Nothing was sent.".into()));
        }
        Ok(())
    }

    pub(crate) fn path(&self) -> String {
        with_query(
            "/dex/quote",
            &[
                ("chain", Some(self.chain.clone())),
                ("tokenIn", Some(self.token_in.clone())),
                ("tokenOut", Some(self.token_out.clone())),
                ("amountIn", Some(self.amount_in.clone())),
                ("slippageBps", self.slippage_bps.map(|v| v.to_string())),
                ("toChain", self.to_chain.clone()),
                ("wallet", self.wallet.clone()),
                ("toAddress", self.to_address.clone()),
            ],
        )
    }
}

/// The body of [`Client::prepare_swap`]. `quote_id` and `wallet` (the
/// paying address) are required.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareSwapRequest {
    pub quote_id: String,
    pub wallet: String,
    /// A route other than the quote's best.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route_index: Option<usize>,
    /// `low`, `normal` or `high` (Ponk's router).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// Ponk's router on EVM: approve without a cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unlimited_approval: Option<bool>,
    /// Ponk's router: the user acknowledged a high price impact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_acknowledged: Option<bool>,
    /// LI.FI: the receiver on the destination chain when it is another kind
    /// of chain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_address: Option<String>,
}

impl PrepareSwapRequest {
    pub fn new(quote_id: impl Into<String>, wallet: impl Into<String>) -> Self {
        Self { quote_id: quote_id.into(), wallet: wallet.into(), ..Self::default() }
    }

    fn check(&self) -> Result<()> {
        if self.quote_id.trim().is_empty() || self.wallet.trim().is_empty() {
            return Err(Error::InvalidArgument("quote_id and wallet are required. Nothing was sent.".into()));
        }
        if let Some(p) = &self.priority {
            if !matches!(p.as_str(), "low" | "normal" | "high") {
                return Err(Error::InvalidArgument("priority is low, normal or high. Nothing was sent.".into()));
            }
        }
        Ok(())
    }
}

/// The body of [`Client::pay`]: an x402 resource ([`PayRequest::x402`]) or
/// an address and an amount ([`PayRequest::to_address`]).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayRequest {
    /// An x402 resource, https only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// With `url`: `GET` (default) or `POST`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// With `url` and `POST`: the request body, sent as is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Instead of `url`: a Solana or Base address to pay.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// With `to`: `solana` or `base`, read from the address when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain: Option<String>,
    /// With `to`: USDC (1 USDC = 1 USD).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount_usd: Option<f64>,
    /// The payee or purpose, shown to the owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// 1 to 128 characters. The same key again answers the first payment
    /// instead of paying twice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

impl PayRequest {
    /// Pay what the x402 resource at `url` asks.
    pub fn x402(url: impl Into<String>) -> Self {
        Self { url: Some(url.into()), ..Self::default() }
    }

    /// Pay `amount_usd` USDC to `to`.
    pub fn to_address(to: impl Into<String>, amount_usd: f64) -> Self {
        Self { to: Some(to.into()), amount_usd: Some(amount_usd), ..Self::default() }
    }

    /// The body as sent: checked, the method upper-cased and the chain read
    /// from the address. [`Client::pay`] runs it first; a refusal here sends
    /// nothing.
    pub fn checked(&self) -> Result<PayRequest> {
        let refuse = |m: &str| Err(Error::InvalidArgument(format!("{m} Nothing was sent.")));
        let mut out = self.clone();
        if let Some(url) = &self.url {
            if self.to.is_some() || self.amount_usd.is_some() || self.chain.is_some() {
                return refuse("give either url (x402) or to with amount_usd, not both.");
            }
            if !url.starts_with("https://") {
                return refuse("an x402 url must be https.");
            }
            if let Some(m) = &self.method {
                let m = m.to_ascii_uppercase();
                if m != "GET" && m != "POST" {
                    return refuse("method is GET or POST.");
                }
                out.method = Some(m);
            }
        } else {
            let (Some(to), Some(amount)) = (&self.to, self.amount_usd) else {
                return refuse("give url (an x402 resource), or to with amount_usd.");
            };
            if self.method.is_some() || self.body.is_some() {
                return refuse("method and body go with url only.");
            }
            if !amount.is_finite() || amount <= 0.0 {
                return refuse("amount_usd must be above 0.");
            }
            let inferred = pay_chain_of(to);
            match (inferred, self.chain.as_deref()) {
                (Some(i), None) => out.chain = Some(i.to_string()),
                (Some(i), Some(c)) if i == c => {}
                _ => {
                    return Err(Error::InvalidArgument(format!(
                        "{to} is not a {} address. Nothing was sent.",
                        self.chain.as_deref().unwrap_or("Solana or Base")
                    )))
                }
            }
        }
        if let Some(k) = &self.idempotency_key {
            if k.is_empty() || k.len() > 128 {
                return refuse("idempotency_key is 1 to 128 characters.");
            }
        }
        Ok(out)
    }
}

/// `base` for a 0x address, `solana` for a base58 one, else `None`.
fn pay_chain_of(address: &str) -> Option<&'static str> {
    let b = address.as_bytes();
    if b.len() == 42 && address.starts_with("0x") && b[2..].iter().all(u8::is_ascii_hexdigit) {
        return Some("base");
    }
    const B58: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    if (32..=44).contains(&b.len()) && b.iter().all(|c| B58.contains(c)) {
        return Some("solana");
    }
    None
}

/// Filters for [`Client::x_feed`]. Every field is optional.
#[derive(Debug, Clone, Default)]
pub struct XFeedQuery {
    /// RFC 3339: the previous page's `next_before`.
    pub before: Option<String>,
    /// RFC 3339: only what was seen after this time.
    pub since: Option<String>,
    /// 1 to 100, default 50.
    pub limit: Option<i64>,
    /// Comma-separated directory categories.
    pub category: Option<String>,
    /// Only posts that name a token.
    pub ca_only: bool,
    pub min_followers: Option<i64>,
    /// One handle.
    pub account: Option<String>,
    /// Text search.
    pub q: Option<String>,
    /// Only posts that were the first call of a token.
    pub first_calls: bool,
    /// Chain ids (or `["all"]`): keeps a post that names a token on one of
    /// them; a post that names no token is always kept. `None` is every
    /// chain (the saved filter on a signed-in read).
    pub chains: Option<Vec<String>>,
}

impl XFeedQuery {
    fn params(&self) -> Result<Vec<(&'static str, Option<String>)>> {
        Ok(vec![
            ("before", self.before.clone()),
            ("since", self.since.clone()),
            ("limit", self.limit.map(|n| n.to_string())),
            ("category", self.category.clone()),
            ("ca", self.ca_only.then(|| "1".to_string())),
            ("minFollowers", self.min_followers.map(|n| n.to_string())),
            ("account", self.account.clone()),
            ("q", self.q.clone()),
            ("first", self.first_calls.then(|| "1".to_string())),
            ("chains", chains_param_owned(self.chains.as_deref())?),
        ])
    }
}

/// Filters for [`Client::calls_feed_with`]. Every field is optional.
#[derive(Debug, Clone, Default)]
pub struct CallsFeedQuery {
    /// `ponk` (the default), `x` or `all`.
    pub source: Option<String>,
    /// One token: a Solana mint or an EVM token id (`eip155:<chain id>:0x...`).
    pub mint: Option<String>,
    /// One caller's wallet.
    pub wallet: Option<String>,
    /// RFC 3339: the previous page's `next_before`.
    pub before: Option<String>,
    pub limit: Option<i64>,
    /// Chain ids (or `["all"]`): calls on tokens on those chains. `None` is
    /// every chain.
    pub chains: Option<Vec<String>>,
}

impl CallsFeedQuery {
    fn params(&self) -> Result<Vec<(&'static str, Option<String>)>> {
        Ok(vec![
            ("source", self.source.clone()),
            ("mint", self.mint.clone()),
            ("wallet", self.wallet.clone()),
            ("before", self.before.clone()),
            ("limit", self.limit.map(|n| n.to_string())),
            ("chains", chains_param_owned(self.chains.as_deref())?),
        ])
    }
}

/// Filters for [`Client::wallets_feed`] and [`Client::wallet_activity`].
#[derive(Debug, Clone, Default)]
pub struct WalletFeedQuery {
    /// The previous page's `next_before`.
    pub before: Option<String>,
    pub limit: Option<i64>,
    /// Comma separated: `buy`, `sell`, `swap`, `lp` or any single kind.
    pub kind: Option<String>,
    pub min_usd: Option<f64>,
    /// Only rows touching this token: a Solana mint or an EVM token id.
    pub token: Option<String>,
    /// Only this wallet (feed only): a Solana address or an EVM `0x` address.
    pub wallet: Option<String>,
    /// Chain ids (or `["all"]`): events on those chains. `None` is every
    /// chain (the saved filter on a signed-in read).
    pub chains: Option<Vec<String>>,
}

impl WalletFeedQuery {
    fn params(&self) -> Result<Vec<(&'static str, Option<String>)>> {
        Ok(vec![
            ("before", self.before.clone()),
            ("limit", self.limit.map(|n| n.to_string())),
            ("kind", self.kind.clone()),
            ("minUsd", self.min_usd.map(|n| n.to_string())),
            ("token", self.token.clone()),
            ("wallet", self.wallet.clone()),
            ("chains", chains_param_owned(self.chains.as_deref())?),
        ])
    }
}

/// Chain ids as the API names them, deduplicated in order: `bnb` is `bsc`,
/// a comma list is split. `None` for an empty list. An id outside
/// [`crate::evm::CHAINS`] is [`Error::InvalidArgument`].
fn chain_ids(chains: &[&str]) -> Result<Option<Vec<String>>> {
    let mut out: Vec<String> = Vec::new();
    for item in chains {
        for part in item.split(',') {
            let word = part.trim().to_ascii_lowercase();
            if word.is_empty() {
                continue;
            }
            let word = if word == "bnb" { "bsc".to_string() } else { word };
            if !crate::evm::CHAINS.contains(&word.as_str()) {
                return Err(Error::InvalidArgument(format!(
                    "unknown chain '{}': chains are {}, or \"all\"",
                    part.trim(),
                    crate::evm::CHAINS.join(", ")
                )));
            }
            if !out.contains(&word) {
                out.push(word);
            }
        }
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The `chains` query value: a comma list of chain ids, or `all`. `None`
/// sends nothing, so a public read covers every chain and a signed-in read
/// the account's saved filter ([`Client::feed_prefs`]).
pub(crate) fn chains_param(chains: Option<&[&str]>) -> Result<Option<String>> {
    let Some(chains) = chains else { return Ok(None) };
    if chains.iter().any(|c| c.trim().eq_ignore_ascii_case("all")) {
        return Ok(Some("all".into()));
    }
    Ok(chain_ids(chains)?.map(|ids| ids.join(",")))
}

fn chains_param_owned(chains: Option<&[String]>) -> Result<Option<String>> {
    match chains {
        None => Ok(None),
        Some(list) => {
            let refs: Vec<&str> = list.iter().map(String::as_str).collect();
            chains_param(Some(&refs))
        }
    }
}

/// A live Server-Sent Events stream from [`Client::stream_social`].
///
/// Call [`SocialStream::next_event`] in a loop: it awaits the next frame and
/// returns one [`StreamEvent`], or `None` once the server closes the stream.
/// The stream is a one-way read and holds its connection open, so iterating it
/// blocks between events.
#[derive(Debug)]
pub struct SocialStream {
    response: reqwest::Response,
    buf: Vec<u8>,
    event: String,
    data: Vec<String>,
}

impl SocialStream {
    fn new(response: reqwest::Response) -> Self {
        SocialStream {
            response,
            buf: Vec::new(),
            event: "message".to_string(),
            data: Vec::new(),
        }
    }

    /// Await the next event, or `None` when the stream ends.
    ///
    /// Parses the event-stream grammar: a blank line dispatches the frame just
    /// read, a line beginning with a colon is a keep-alive comment, `event:`
    /// sets the name and every `data:` line appends to the payload. The payload
    /// is decoded as JSON, or wrapped as `{"raw": <text>}` when it is not JSON.
    pub async fn next_event(&mut self) -> Result<Option<StreamEvent>> {
        loop {
            while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line_bytes);
                let line = line.trim_end_matches(['\r', '\n']);
                if line.is_empty() {
                    if !self.data.is_empty() {
                        let event = std::mem::replace(&mut self.event, "message".to_string());
                        let payload = self.data.join("\n");
                        self.data.clear();
                        return Ok(Some(StreamEvent {
                            event,
                            data: parse_sse_data(&payload),
                        }));
                    }
                    self.event = "message".to_string();
                    continue;
                }
                if line.starts_with(':') {
                    continue;
                }
                let (field, value) = match line.split_once(':') {
                    Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
                    None => (line, ""),
                };
                match field {
                    "event" => self.event = value.to_string(),
                    "data" => self.data.push(value.to_string()),
                    _ => {}
                }
            }
            match self.response.chunk().await? {
                Some(bytes) => self.buf.extend_from_slice(&bytes),
                None => return Ok(None),
            }
        }
    }
}

/// Decode one SSE data payload: JSON when it parses, else `{"raw": <text>}`.
fn parse_sse_data(payload: &str) -> serde_json::Value {
    if payload.is_empty() {
        return serde_json::Value::Object(serde_json::Map::new());
    }
    serde_json::from_str(payload)
        .unwrap_or_else(|_| serde_json::json!({ "raw": payload }))
}

/// Read a field of a JSON object as a string, stringifying a number. Absent or
/// null fields read as empty, which the caller rejects.
fn json_str(body: &serde_json::Value, key: &str) -> String {
    match body.get(key) {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// Builder for [`Client`].
#[derive(Debug, Clone)]
pub struct ClientBuilder {
    base_url: String,
    web_url: Option<String>,
    api_key: Option<String>,
    timeout: Duration,
    fund_timeout: Duration,
    http: Option<reqwest::Client>,
}

impl ClientBuilder {
    /// The `ponk_live_...` secret from Settings, API keys.
    pub fn api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    /// The web app origin, for [`Client::hot_pools`] and
    /// [`Client::opportunities`]. Only needed when the two origins are split,
    /// as in local development (API on one port, app on another): by default
    /// it is the base URL with its `/api` suffix removed, so the production
    /// base `https://ponk.exchange/api` reads the boards from
    /// `https://ponk.exchange`.
    pub fn web_url(mut self, web_url: impl Into<String>) -> Self {
        self.web_url = Some(web_url.into());
        self
    }

    /// Timeout for read and control calls.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Timeout for `compound`, `withdraw` and `exit`.
    pub fn fund_timeout(mut self, timeout: Duration) -> Self {
        self.fund_timeout = timeout;
        self
    }

    /// Send through an existing `reqwest::Client`, to share its connection
    /// pool or carry a proxy setting.
    pub fn http_client(mut self, http: reqwest::Client) -> Self {
        self.http = Some(http);
        self
    }

    pub fn build(self) -> Result<Client> {
        let base_url = self.base_url.trim_end_matches('/').to_string();
        if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
            return Err(Error::InvalidBaseUrl(self.base_url));
        }
        let web_url = match self.web_url {
            Some(raw) => {
                let web = raw.trim_end_matches('/').to_string();
                if !(web.starts_with("http://") || web.starts_with("https://")) {
                    return Err(Error::InvalidBaseUrl(raw));
                }
                web
            }
            None => base_url
                .strip_suffix("/api")
                .map(str::to_string)
                .unwrap_or_else(|| base_url.clone()),
        };
        let http = match self.http {
            Some(http) => http,
            None => reqwest::Client::builder().build()?,
        };
        Ok(Client {
            http,
            base_url,
            web_url,
            api_key: self.api_key,
            timeout: self.timeout,
            fund_timeout: self.fund_timeout,
        })
    }
}

/// The DEX leg of the API wraps every success as `{"data": ...}`.
#[derive(serde::Deserialize)]
struct DexData<T> {
    data: T,
}

/// Percent-encode one path segment, so an id can never change the route.
fn seg(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_base_url_must_be_absolute() {
        assert!(matches!(
            Client::new("ponk.exchange/api", "k"),
            Err(Error::InvalidBaseUrl(_))
        ));
        assert!(Client::new("https://ponk.exchange/api", "k").is_ok());
    }

    #[test]
    fn a_trailing_slash_does_not_double_up() {
        let c = Client::new("https://ponk.exchange/api/", "k").unwrap();
        assert_eq!(c.base_url(), "https://ponk.exchange/api");
        assert_eq!(c.url("/v1/me"), "https://ponk.exchange/api/v1/me");
    }

    #[test]
    fn the_web_origin_is_the_base_without_its_api_suffix() {
        // Production shape: the boards live one level above the API.
        let c = Client::public("https://ponk.exchange/api").unwrap();
        assert_eq!(c.web_url(), "https://ponk.exchange");
        // A base with no /api suffix is its own web origin.
        let c = Client::public("http://127.0.0.1:8080").unwrap();
        assert_eq!(c.web_url(), "http://127.0.0.1:8080");
        // Split origins, as in local development, are set explicitly.
        let c = Client::builder("http://127.0.0.1:8080/api")
            .web_url("http://127.0.0.1:3000/")
            .build()
            .unwrap();
        assert_eq!(c.web_url(), "http://127.0.0.1:3000");
        // And a relative web origin is refused like a relative base.
        assert!(matches!(
            Client::builder("https://ponk.exchange/api").web_url("ponk.exchange").build(),
            Err(Error::InvalidBaseUrl(_))
        ));
    }

    #[test]
    fn the_board_and_pool_list_queries_use_the_servers_names() {
        assert_eq!(
            with_query(
                "/pools/board",
                &[("view", Some("hot".into())), ("q", Some("SOL USDC".into()))]
            ),
            "/pools/board?view=hot&q=SOL%20USDC"
        );
        assert_eq!(
            with_query(
                "/dex/dlmm/pools",
                &[
                    ("page", Some("2".into())),
                    ("pageSize", Some("25".into())),
                    ("sortBy", Some("fees_24h".into())),
                    ("q", None),
                ]
            ),
            "/dex/dlmm/pools?page=2&pageSize=25&sortBy=fees_24h"
        );
    }

    #[test]
    fn the_dex_envelope_unwraps_to_the_page() {
        let d: DexData<DlmmPoolPage> =
            serde_json::from_str(r#"{"data":{"pools":[],"total":0,"page":1,"pageSize":50,"pages":0}}"#).unwrap();
        assert_eq!(d.data.page, Some(1));
    }

    #[test]
    fn a_path_segment_cannot_escape_its_route() {
        assert_eq!(seg("../../health"), "..%2F..%2Fhealth");
        assert_eq!(
            seg("018f0000-0000-7000-8000-000000000000"),
            "018f0000-0000-7000-8000-000000000000"
        );
    }

    #[test]
    fn a_range_cost_path_keeps_the_query_outside_the_segments() {
        let c = Client::public("https://ponk.exchange/api").unwrap();
        let path = format!(
            "/pools/{}/{}/range-cost?bins={}",
            seg("meteora_dlmm"),
            seg("a?bins=1"),
            70
        );
        assert_eq!(
            c.url(&path),
            "https://ponk.exchange/api/pools/meteora_dlmm/a%3Fbins%3D1/range-cost?bins=70"
        );
    }

    #[test]
    fn fund_calls_get_the_longer_timeout() {
        let c = Client::new("https://ponk.exchange/api", "k").unwrap();
        assert!(c.fund_timeout() > DEFAULT_TIMEOUT);
    }

    #[test]
    fn the_exits_body_omits_an_absent_block() {
        let tp = serde_json::json!({ "stop_loss_pct": 10.0, "take_profit_pct": null });
        assert_eq!(
            exits_body(Some(&tp), None),
            serde_json::json!({ "tp_sl": { "stop_loss_pct": 10.0, "take_profit_pct": null } })
        );
        let auto = serde_json::json!({ "accumulate_fees": true });
        assert_eq!(
            exits_body(None, Some(&auto)),
            serde_json::json!({ "automation": { "accumulate_fees": true } })
        );
    }

    #[test]
    fn the_auto_compound_body_omits_unset_floors() {
        assert_eq!(
            auto_compound_body(false, None, None),
            serde_json::json!({ "auto_compound": false })
        );
        assert_eq!(
            auto_compound_body(true, Some(1000), Some(0.5)),
            serde_json::json!({
                "auto_compound": true,
                "compound_min_claimable_base_units": 1000,
                "compound_min_claimable_usd": 0.5
            })
        );
    }

    /// One request against a throwaway local server: what goes on the wire
    /// for a config edit is a PATCH to the agent's `/config` with the patch
    /// verbatim, nulls included, and the bearer key.
    #[tokio::test]
    async fn update_config_patches_the_config_route_with_the_patch_verbatim() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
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
            let body = r#"{"id":"a1","recenter_mode":"extend"}"#;
            write!(
                sock,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
            String::from_utf8(buf).unwrap()
        });
        let c = Client::new(format!("http://{addr}"), "ponk_live_k").unwrap();
        let patch = serde_json::json!({ "recenter_mode": "extend", "ping_pong_bid_bins": null });
        let agent = c.update_config("a1", &patch).await.unwrap();
        assert_eq!(agent.id.as_deref(), Some("a1"));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("PATCH /v1/agents/a1/config HTTP/1.1\r\n"), "{raw}");
        assert!(raw.to_ascii_lowercase().contains("authorization: bearer ponk_live_k"), "{raw}");
        let body = &raw[raw.find("\r\n\r\n").unwrap() + 4..];
        let sent: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(sent, patch);
    }

    #[test]
    fn the_tracker_queries_use_the_servers_camel_case_names() {
        let q = XFeedQuery { limit: Some(2), ca_only: true, min_followers: Some(1000), category: Some("kol,news".into()), ..Default::default() };
        assert_eq!(
            with_query("/public/x/feed", &q.params().unwrap()),
            "/public/x/feed?limit=2&category=kol%2Cnews&ca=1&minFollowers=1000"
        );
        assert_eq!(with_query("/public/x/feed", &XFeedQuery::default().params().unwrap()), "/public/x/feed");
        let w = WalletFeedQuery { kind: Some("lp".into()), min_usd: Some(50.0), ..Default::default() };
        assert_eq!(with_query("/public/wallets/feed", &w.params().unwrap()), "/public/wallets/feed?kind=lp&minUsd=50");
    }

    #[test]
    fn the_chains_value_is_one_comma_list_or_all() {
        assert_eq!(chains_param(None).unwrap(), None);
        assert_eq!(chains_param(Some(&["all"])).unwrap().as_deref(), Some("all"));
        assert_eq!(chains_param(Some(&["solana", "bsc"])).unwrap().as_deref(), Some("solana,bsc"));
        assert_eq!(chains_param(Some(&["bnb", "bsc"])).unwrap().as_deref(), Some("bsc"));
        assert_eq!(chains_param(Some(&crate::evm::CHAINS)).unwrap().unwrap(), crate::evm::CHAINS.join(","));
        assert_eq!(chains_param(Some(&[])).unwrap(), None);
        assert!(matches!(chains_param(Some(&["sol"])), Err(Error::InvalidArgument(_))));
        assert_eq!(
            with_query("/public/agents-leaderboard", &[("chains", chains_param(Some(&["solana", "bsc"])).unwrap())]),
            "/public/agents-leaderboard?chains=solana%2Cbsc"
        );
        assert_eq!(evm_plan_sentence("$200 in bnb", None, None).unwrap(), "$200 in bnb");
        assert_eq!(evm_plan_sentence("$200 in bnb.", Some("bid_ask"), Some("above")).unwrap(), "$200 in bnb, bid-ask shape, one sided above");
    }

    #[test]
    fn a_query_carries_only_the_set_parameters_encoded() {
        assert_eq!(with_query("/v1/points/leaderboard", &[("limit", None), ("offset", None)]), "/v1/points/leaderboard");
        assert_eq!(
            with_query("/v1/referral/handle/check", &[("handle", Some("a b&c".into()))]),
            "/v1/referral/handle/check?handle=a%20b%26c"
        );
        assert_eq!(
            with_query("/x", &[("limit", Some("5".into())), ("offset", None), ("hours", Some("48".into()))]),
            "/x?limit=5&hours=48"
        );
    }

    #[test]
    fn the_share_body_omits_an_unset_onchain_switch() {
        assert_eq!(share_body(true, None), serde_json::json!({ "hide_usd": true }));
        assert_eq!(
            share_body(false, Some(true)),
            serde_json::json!({ "hide_usd": false, "show_onchain": true })
        );
    }

    #[test]
    fn a_leaderboard_row_decodes_and_copies_into_a_create_body() {
        let row: LeaderboardRow = serde_json::from_value(serde_json::json!({
            "rank": 1, "slug": "abc123", "pnl_usd": "12.34", "fees_earned_usd": null,
            "spark": [1.0, null], "future_field": true,
            "copy": { "dex": "meteora_dlmm", "pool_address": "POOL", "strategy": "bin_rebalancer",
                      "config": { "kind": "bin_rebalancer", "target_bin_width": 11 } }
        }))
        .unwrap();
        assert_eq!(row.pnl_usd.as_deref(), Some("12.34"));
        assert!(row.fees_earned_usd.is_none());
        assert_eq!(row.spark, vec![Some(1.0), None]);
        let agent = row.copy.to_new_agent("copy", "GYdJ").expect("a copy block");
        assert_eq!(agent.pool_address.as_deref(), Some("POOL"));
        assert_eq!(agent.config["target_bin_width"], 11);
        assert!(AgentCopy::default().to_new_agent("x", "y").is_none());
    }

    /// A one-request local server answering `body`; returns the raw request.
    fn one_shot(body: &'static str) -> (String, std::thread::JoinHandle<String>) {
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
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
            String::from_utf8(buf).unwrap()
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn unfollow_sends_a_delete_with_the_key() {
        let (base, server) = one_shot(r#"{"slug":"abc123","following":false,"followers":2}"#);
        let c = Client::new(base, "ponk_live_k").unwrap();
        let f = c.unfollow("abc123").await.unwrap();
        assert_eq!(f.following, Some(false));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("DELETE /v1/follows/abc123 HTTP/1.1\r\n"), "{raw}");
        assert!(raw.to_ascii_lowercase().contains("authorization: bearer ponk_live_k"), "{raw}");
    }

    #[tokio::test]
    async fn the_public_board_needs_no_key_and_passes_the_window() {
        let (base, server) = one_shot(r#"{"ranked":[],"unranked":[],"window":"30d"}"#);
        let c = Client::public(base).unwrap();
        let board = c.leaderboard(Some("30d")).await.unwrap();
        assert_eq!(board.window.as_deref(), Some("30d"));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("GET /public/agents-leaderboard?window=30d HTTP/1.1\r\n"), "{raw}");
        assert!(!raw.to_ascii_lowercase().contains("authorization:"), "{raw}");
    }

    #[tokio::test]
    async fn claim_handle_posts_the_handle() {
        let (base, server) = one_shot(r#"{"code":"kader","handle":"kader","codes":[]}"#);
        let c = Client::new(base, "ponk_live_k").unwrap();
        let r = c.claim_handle("kader").await.unwrap();
        assert_eq!(r.handle.as_deref(), Some("kader"));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/referral/handle HTTP/1.1\r\n"), "{raw}");
        let body = &raw[raw.find("\r\n\r\n").unwrap() + 4..];
        assert_eq!(serde_json::from_str::<serde_json::Value>(body).unwrap(), serde_json::json!({ "handle": "kader" }));
    }

    fn body_of(raw: &str) -> serde_json::Value {
        serde_json::from_str(&raw[raw.find("\r\n\r\n").unwrap() + 4..]).unwrap()
    }

    #[tokio::test]
    async fn create_agents_posts_the_batch() {
        let (base, server) = one_shot(
            r#"{"batch_id":"b","kind":"create","total":1,"done":1,"failed":0,"running":0,
            "items":[{"index":0,"agent_id":"a1","outcome":"done","ok":true,"status":200,
            "result":{"agent":{"id":"a1","name":"fleet 1"},"wallet":{"pubkey":"W"}}}]}"#,
        );
        let c = Client::new(base, "k").unwrap();
        let agent = NewAgent::new("fleet 1", "OWNER", "meteora_dlmm", "bin_rebalancer", serde_json::json!({}))
            .pool_address("P")
            .dry_run(true);
        let b = c.create_agents(&[agent], true).await.unwrap();
        assert_eq!((b.total, b.done, b.running), (1, 1, 0));
        assert_eq!(b.items[0].agent().unwrap().name.as_deref(), Some("fleet 1"));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/agents/batch HTTP/1.1\r\n"), "{raw}");
        let body = body_of(&raw);
        assert_eq!(body["create_wallets"], true);
        assert_eq!(body["agents"][0]["dry_run"], true);
    }

    #[tokio::test]
    async fn fund_prepare_sends_agent_ids_and_reads_the_plan() {
        let (base, server) = one_shot(
            r#"{"owner":"OWNER","ok":true,"total_lamports":2,"network_fee_lamports":5000,
            "transactions":[{"index":0,"unsigned_tx_b64":"AQAB","transfers":[{"agent_id":"a1","to":"W1","lamports":1},
            {"agent_id":"a2","to":"W2","lamports":1}],"total_lamports":2,"simulated":true}],
            "items":[],"needs_mandate":["a1","a2"],"sign_urls":["https://ponk.exchange/agents/fund?a=a1:1,a2:1"]}"#,
        );
        let c = Client::new(base, "k").unwrap();
        let plan = c
            .fund_prepare(&[FundRequest::top_up("a1"), FundRequest::exact("a2", 1)])
            .await
            .unwrap();
        assert_eq!(plan.transactions[0].transfers.len(), 2);
        assert_eq!(plan.needs_mandate, vec!["a1", "a2"]);
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/agents/fund/prepare HTTP/1.1\r\n"), "{raw}");
        assert_eq!(
            body_of(&raw),
            serde_json::json!({ "transfers": [{ "agent_id": "a1" }, { "agent_id": "a2", "lamports": 1 }] })
        );
    }

    #[tokio::test]
    async fn exit_all_agents_sends_all_true() {
        let (base, server) = one_shot(r#"{"batch_id":"b","kind":"exit","total":0,"items":[]}"#);
        let c = Client::new(base, "k").unwrap();
        c.exit_all_agents().await.unwrap();
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/agents/batch/exit HTTP/1.1\r\n"), "{raw}");
        assert_eq!(body_of(&raw), serde_json::json!({ "all": true }));
    }

    #[tokio::test]
    async fn the_fleet_page_decodes_typed_parts() {
        let (base, server) = one_shot(
            r#"{"total":1,"offset":0,"limit":25,"next_offset":null,"rows":[{"agent":{"id":"a1"},
            "wallet":{"pubkey":"W","lamports":10,"withdrawable_lamports":5},"mandate":null,
            "performance":{"pnl_usd":null},"read_errors":[]}]}"#,
        );
        let c = Client::new(base, "k").unwrap();
        let rows = c.fleet_all(Some(25)).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].wallet.as_ref().unwrap().withdrawable_lamports, Some(5));
        assert!(rows[0].mandate.is_none());
        let raw = server.join().unwrap();
        assert!(raw.starts_with("GET /v1/agents/fleet?limit=25 HTTP/1.1\r\n"), "{raw}");
    }

    #[tokio::test]
    async fn an_empty_204_style_body_is_ok_for_delete() {
        let (base, server) = one_shot("");
        let c = Client::new(base, "k").unwrap();
        c.delete_agent("a1").await.unwrap();
        let raw = server.join().unwrap();
        assert!(raw.starts_with("DELETE /v1/agents/a1 HTTP/1.1\r\n"), "{raw}");
    }

    #[tokio::test]
    async fn update_notify_settings_puts_only_the_set_switches() {
        let (base, server) = one_shot(r#"{"rebalance_telegram":false,"mandate_telegram":true,"weekly_recap_telegram":true}"#);
        let c = Client::new(base, "k").unwrap();
        let s = c
            .update_notify_settings(&NotifySettings {
                rebalance_telegram: Some(false),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(s.mandate_telegram, Some(true));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("PUT /v1/notify-settings HTTP/1.1\r\n"), "{raw}");
        assert_eq!(body_of(&raw), serde_json::json!({ "rebalance_telegram": false }));
    }

    #[test]
    fn an_order_intent_serializes_to_the_servers_wire_shape() {
        let v = serde_json::to_value(OrderIntent::limit("USDC", "SOL", 25_000_000, 150.0)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "kind": "limit", "input_mint": "USDC", "output_mint": "SOL", "amount": "25000000", "target_usd": 150.0 })
        );
        let d = serde_json::to_value(OrderIntent::dca("USDC", "SOL", 10, 5, 86_400)).unwrap();
        assert_eq!(d["kind"], "dca");
        assert_eq!(d["count"], 5);
        assert!(d.get("band").is_none());
        let t = serde_json::to_value(OrderIntent::trailing("SOL", "USDC", 1, 500)).unwrap();
        assert_eq!(t["trailing_bps"], 500);
        assert!(t.get("target_usd").is_none());
    }

    #[tokio::test]
    async fn plan_orders_posts_intents_and_reads_the_link() {
        let (base, server) = one_shot(
            r#"{"sign_url":"https://ponk.exchange/orders/sign?w=W&c=all","wallet":"W","orders":[],"cancel":[],"cancel_all":true,"signatures":"x","notes":["n"]}"#,
        );
        let c = Client::new(base, "k").unwrap();
        let plan = c
            .plan_orders(&[OrderIntent::limit("USDC", "SOL", 1, 1.0)], &[], true)
            .await
            .unwrap();
        assert!(plan.sign_url.unwrap().starts_with("https://ponk.exchange/orders/sign"));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/orders/plan HTTP/1.1\r\n"), "{raw}");
        let body = body_of(&raw);
        assert_eq!(body["cancel_all"], true);
        assert_eq!(body["orders"][0]["kind"], "limit");
    }

    #[tokio::test]
    async fn an_order_call_sends_the_jupiter_session_header() {
        let (base, server) = one_shot(r#"{"transaction":"AQ","requestId":"rq","mint":"USDC","amount":"25"}"#);
        let c = Client::new(base, "ponk_live_k").unwrap();
        let craft = c
            .craft_order_deposit("eyJhbGciOiJIUzI1NiJ9.x.sig", "USDC", "SOL", 25, "price", Some("single"))
            .await
            .unwrap();
        assert_eq!(craft.request_id.as_deref(), Some("rq"));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/orders/deposit/craft HTTP/1.1\r\n"), "{raw}");
        let lower = raw.to_ascii_lowercase();
        assert!(lower.contains("x-jupiter-session: eyjhbgcioijiuzi1nij9.x.sig"), "{raw}");
        assert!(lower.contains("authorization: bearer ponk_live_k"), "{raw}");
        let body = body_of(&raw);
        assert_eq!(body["amount"], "25");
        assert_eq!(body["orderSubType"], "single");
        assert!(body.get("userAddress").is_none());
    }

    #[tokio::test]
    async fn cancel_all_orders_sends_all_true() {
        let (base, server) = one_shot(
            r#"{"total":1,"prepared":1,"failed":0,"items":[{"family":"price","id":"ord-1","ok":true,"result":{"id":"ord-1","transaction":"AQ","requestId":"rq"}}]}"#,
        );
        let c = Client::new(base, "k").unwrap();
        let b = c.cancel_orders("tokentokentoken1", &[], true).await.unwrap();
        assert_eq!(b.items[0].cancel().unwrap().request_id.as_deref(), Some("rq"));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/orders/cancel HTTP/1.1\r\n"), "{raw}");
        assert_eq!(body_of(&raw), serde_json::json!({ "orders": [], "all": true }));
    }

    #[tokio::test]
    async fn follow_leaders_batches_the_agents() {
        let (base, server) = one_shot(r#"{"total":1,"succeeded":1,"failed":0,"items":[{"key":"a1","ok":true}]}"#);
        let c = Client::new(base, "k").unwrap();
        let r = c.follow_leaders(&["a1"], false, false).await.unwrap();
        assert_eq!(r.succeeded, Some(1));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/agents/follow/batch HTTP/1.1\r\n"), "{raw}");
        assert_eq!(
            body_of(&raw),
            serde_json::json!({ "items": [{ "agent_id": "a1", "auto_follow_pool_moves": false }], "unfollow": false })
        );
    }

    #[tokio::test]
    async fn the_clouds_withdraw_names_no_owner() {
        let (base, server) = one_shot(r#"{"unsigned_tx_b64":"AQAB","recent_blockhash":"H"}"#);
        let c = Client::new(base, "k").unwrap();
        let p = c.lp_withdraw_prepare("ponk_clouds", "P", "POS", 10_000).await.unwrap();
        assert_eq!(p.unsigned_tx_b64.as_deref(), Some("AQAB"));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/lp/ponk_clouds/withdraw/prepare HTTP/1.1\r\n"), "{raw}");
        let body = body_of(&raw);
        assert!(body.get("owner").is_none());
        assert_eq!(body["bps_to_remove"], 10_000);
    }

    #[tokio::test]
    async fn clear_logs_is_a_delete() {
        let (base, server) = one_shot(r#"{"deleted":3,"hidden":3,"cleared_before":"2026-10-23T00:00:00Z"}"#);
        let c = Client::new(base, "k").unwrap();
        let r = c.clear_logs().await.unwrap();
        assert_eq!(r.hidden, Some(3));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("DELETE /v1/logs HTTP/1.1\r\n"), "{raw}");
    }

    #[tokio::test]
    async fn rank_presets_posts_only_set_fields() {
        let (base, server) = one_shot(r#"{"rows":[{"id":"t1"}],"cached":false,"window_days":7}"#);
        let c = Client::new(base, "k").unwrap();
        let r = c
            .rank_presets(&RankRequest {
                dex: "meteora_dlmm".into(),
                pool: "POOL".into(),
                window_days: Some(7),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(r.rows.len(), 1);
        assert_eq!(r.extra["window_days"], 7);
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/presets/rank HTTP/1.1\r\n"), "{raw}");
        assert_eq!(body_of(&raw), serde_json::json!({ "dex": "meteora_dlmm", "pool": "POOL", "window_days": 7 }));
    }

    #[tokio::test]
    async fn the_damm_v2_open_sends_two_amounts_as_strings_and_no_range() {
        let (base, server) = one_shot(
            r#"{"unsigned_tx_b64":"AQAB","recent_blockhash":"H","position_address":"POS","position_nft_mint":"NFT"}"#,
        );
        let c = Client::public(base).unwrap();
        let p = c.damm_v2_open_prepare("POOL", "OWNER", u64::MAX, 0, None).await.unwrap();
        assert_eq!(p.position_address.as_deref(), Some("POS"));
        assert_eq!(p.position_nft_mint.as_deref(), Some("NFT"));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /public/lp/meteora_damm_v2/open/prepare HTTP/1.1\r\n"), "{raw}");
        assert_eq!(
            body_of(&raw),
            serde_json::json!({ "pool_address": "POOL", "owner": "OWNER", "amount_x": "18446744073709551615", "amount_y": "0" })
        );
    }

    #[tokio::test]
    async fn the_damm_v2_open_passes_slippage_when_set() {
        let (base, server) = one_shot(r#"{"unsigned_tx_b64":"AQAB"}"#);
        let c = Client::public(base).unwrap();
        c.damm_v2_open_prepare("POOL", "OWNER", 1, 2, Some(50)).await.unwrap();
        assert_eq!(body_of(&server.join().unwrap())["max_slippage_bps"], 50);
    }

    #[tokio::test]
    async fn the_damm_v2_claim_reads_the_fee_review() {
        let (base, server) = one_shot(
            r#"{"unsigned_tx_b64":"AQAB","recent_blockhash":"H","fee":{"bps":800},"fee_event_ids":["e1"]}"#,
        );
        let c = Client::public(base).unwrap();
        let p = c.damm_v2_claim_prepare("POOL", "POS", "OWNER").await.unwrap();
        assert_eq!(p.fee.as_ref().unwrap()["bps"], 800);
        assert_eq!(p.fee_event_ids, vec!["e1".to_string()]);
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /public/lp/meteora_damm_v2/claim/prepare HTTP/1.1\r\n"), "{raw}");
        assert_eq!(body_of(&raw), serde_json::json!({ "pool_address": "POOL", "position": "POS", "owner": "OWNER" }));
    }

    #[tokio::test]
    async fn the_damm_v2_withdraw_on_the_key_route_reads_closes_position() {
        let (base, server) = one_shot(r#"{"unsigned_tx_b64":"AQAB","fee_event_ids":[],"closes_position":false}"#);
        let c = Client::new(base, "k").unwrap();
        let p = c.lp_withdraw_prepare("meteora_damm_v2", "POOL", "POS", 10_000).await.unwrap();
        assert_eq!(p.closes_position, Some(false));
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /v1/lp/meteora_damm_v2/withdraw/prepare HTTP/1.1\r\n"), "{raw}");
        assert!(body_of(&raw).get("owner").is_none());
    }

    #[tokio::test]
    async fn the_public_withdraw_and_add_name_the_owner() {
        let (base, server) = one_shot(r#"{"unsigned_tx_b64":"AQAB"}"#);
        let c = Client::public(base).unwrap();
        c.lp_withdraw_prepare_public("meteora_damm_v2", "POOL", "POS", "OWNER", 2_500).await.unwrap();
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /public/lp/meteora_damm_v2/withdraw/prepare HTTP/1.1\r\n"), "{raw}");
        assert_eq!(
            body_of(&raw),
            serde_json::json!({ "pool_address": "POOL", "position": "POS", "owner": "OWNER", "bps_to_remove": 2500 })
        );

        let (base, server) = one_shot(r#"{"unsigned_tx_b64":"AQAB","recent_blockhash":"H"}"#);
        let c = Client::public(base).unwrap();
        c.lp_add_liquidity_prepare("meteora_damm_v2", "POOL", "POS", "OWNER", 5, 7).await.unwrap();
        let raw = server.join().unwrap();
        assert!(raw.starts_with("POST /public/lp/meteora_damm_v2/add-liquidity/prepare HTTP/1.1\r\n"), "{raw}");
        assert_eq!(
            body_of(&raw),
            serde_json::json!({ "pool_address": "POOL", "position": "POS", "owner": "OWNER", "amount_x": "5", "amount_y": "7" })
        );
    }

    #[tokio::test]
    async fn pool_history_paths_and_absent_stays_absent() {
        let (base, server) = one_shot(
            r#"{"dex":"meteora_dlmm","pool":"P","resolution":"day",
                "window":{"bucket_secs":86400,"from":10,"to":20,"buckets_in_window":3,"buckets_served":1,
                          "omitted":{"before_pool_created":0,"no_recorded_activity":2},"pool_created_at":null},
                "sources":{"tvl_usd":{"status":"not_published","source":null,"detail":"none"}},
                "points":[{"ts":10,"date":"d","volume_usd":100.0,"fees_usd":0.25,"tvl_usd":null}],
                "current":{"tvl_usd":5.0},"edge":{"status":"not_measured_recently"},"generated_at":30}"#,
        );
        let c = Client::public(base).unwrap();
        let h = c.pool_history("meteora_dlmm", "P", Some("day"), Some(3)).await.unwrap();
        let raw = server.join().unwrap();
        assert!(raw.starts_with("GET /public/pools/meteora_dlmm/P/history?resolution=day&buckets=3 HTTP/1.1\r\n"), "{raw}");
        assert_eq!(h.points.len(), 1);
        assert_eq!(h.points[0].fees_usd, Some(0.25));
        assert_eq!(h.points[0].tvl_usd, None);
        let w = h.window.unwrap();
        assert_eq!(w.omitted.unwrap().no_recorded_activity, Some(2));
        assert_eq!(w.pool_created_at, None);
        let tvl = h.sources.unwrap().tvl_usd.unwrap();
        assert_eq!(tvl.status.as_deref(), Some("not_published"));
        assert_eq!(tvl.source, None);
        assert_eq!(h.edge.unwrap().status.as_deref(), Some("not_measured_recently"));

        let (base, server) = one_shot(r#"{"points":[]}"#);
        let c = Client::new(base, "k").unwrap();
        c.pool_history_keyed("orca", "P", None, None).await.unwrap();
        let raw = server.join().unwrap();
        assert!(raw.starts_with("GET /v1/pools/orca/P/history HTTP/1.1\r\n"), "{raw}");
    }

    #[tokio::test]
    async fn the_pool_read_carries_the_sell_check() {
        let (base, server) = one_shot(
            r#"{"dex":"meteora_damm_v2","pool_address":"P","bin_step":0,"active_bin_id":0,
                "price_divergence":0.01,"mispricing_warning":null,"sell_warning":"may not be sellable"}"#,
        );
        let c = Client::public(base).unwrap();
        let p = c.pool("meteora_damm_v2", "P").await.unwrap();
        assert_eq!(p.sell_warning.as_deref(), Some("may not be sellable"));
        assert_eq!(p.mispricing_warning, None);
        assert_eq!(p.price_divergence, Some(0.01));
        assert!(server.join().unwrap().starts_with("GET /pools/meteora_damm_v2/P HTTP/1.1\r\n"));
    }

    #[tokio::test]
    async fn copy_alerts_is_a_settings_switch() {
        let (base, server) = one_shot(
            r#"{"rebalance_telegram":false,"mandate_telegram":true,"weekly_recap_telegram":false,
                "comments_telegram":true,"copy_alerts":false}"#,
        );
        let c = Client::new(base, "k").unwrap();
        let s = c
            .update_notify_settings(&NotifySettings { copy_alerts: Some(false), ..Default::default() })
            .await
            .unwrap();
        assert_eq!(s.copy_alerts, Some(false));
        assert_eq!(s.comments_telegram, Some(true));
        assert_eq!(body_of(&server.join().unwrap()), serde_json::json!({ "copy_alerts": false }));
    }
    // -- EVM chains (0.15.0) -------------------------------------------------
    //
    // The bodies are the files in `tests/fixtures/evm`. The chain list, the
    // three pool boards, the v4 pool and the gas coin token are answers the
    // public routes gave on 2026-11-10, cut down to a few rows. The agent,
    // wallet, position, performance, exit, mandate, positions, plan and fleet
    // bodies are written field for field from the routes document and the
    // server's own Serialize structs, with illustrative values.

    macro_rules! fx {
        ($name:literal) => {
            include_str!(concat!("../tests/fixtures/evm/", $name))
        };
    }

    const EVM_AGENT: &str = "0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2b";
    const EVM_POOL: &str = "eip155:56:0x92b7807bf19b7dddf89b706143896d05228f3121";
    const EVM_POOL_SEG: &str = "eip155%3A56%3A0x92b7807bf19b7dddf89b706143896d05228f3121";
    const EVM_WITHDRAW: &str = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed";
    const SOL_WALLET: &str = "GYdJfRSHhDAVVEz8optL8aGSQKd5daSZ9Ao3sVLZRkEe";

    fn request_line(raw: &str) -> &str {
        raw.lines().next().unwrap_or("")
    }

    fn has_key(raw: &str) -> bool {
        raw.to_ascii_lowercase().contains("authorization: bearer ponk_live_k")
    }

    /// Like `one_shot`, with a status and a body of the caller's choosing.
    fn one_shot_status(status: u16, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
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
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
            String::from_utf8(buf).unwrap()
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn evm_chains_lists_six_chains_with_their_venues() {
        let (base, server) = one_shot(fx!("chains.json"));
        let chains = Client::public(base).unwrap().evm_chains().await.unwrap();
        let raw = server.join().unwrap();
        assert_eq!(request_line(&raw), "GET /public/evm/chains HTTP/1.1");
        assert!(!raw.to_ascii_lowercase().contains("authorization:"), "{raw}");
        assert_eq!(chains.read_enabled, Some(true));
        assert_eq!(chains.chains.len(), 7);
        let bsc = chains.chain("bsc").unwrap();
        assert_eq!((bsc.evm_chain_id, bsc.native_symbol.as_deref()), (Some(56), Some("BNB")));
        assert!(bsc.venues.iter().any(|v| v == "pancakeswap_v3"));
        assert_eq!(chains.chain("solana").unwrap().evm_chain_id, None);
        assert!(chains.chain("polygon").is_none());
        // The crate's own tables agree with what the server states.
        for row in &chains.chains {
            let id = row.id.as_deref().unwrap();
            if let Some(cid) = row.evm_chain_id {
                assert_eq!(crate::evm::chain_id(id), Some(cid), "{id}");
                assert_eq!(crate::evm::native_symbol(id), row.native_symbol.as_deref(), "{id}");
                for venue in &row.venues {
                    assert!(crate::evm::venue_chains(venue).contains(&id), "{venue} on {id}");
                }
            }
        }
    }

    #[tokio::test]
    async fn the_keyed_evm_reads_use_the_v1_twins_with_the_key() {
        let (base, server) = one_shot(fx!("chains.json"));
        Client::new(base, "ponk_live_k").unwrap().evm_chains_keyed().await.unwrap();
        let raw = server.join().unwrap();
        assert_eq!(request_line(&raw), "GET /v1/evm/chains HTTP/1.1");
        assert!(has_key(&raw), "{raw}");

        let (base, server) = one_shot(fx!("board_bsc.json"));
        Client::new(base, "ponk_live_k").unwrap().evm_pools_keyed("bsc", None).await.unwrap();
        assert_eq!(request_line(&server.join().unwrap()), "GET /v1/evm/bsc/board HTTP/1.1");

        let (base, server) = one_shot(fx!("pool_base.json"));
        let pool = Client::new(base, "ponk_live_k")
            .unwrap()
            .evm_pool_keyed("eip155:8453:0x4a7af46bc8abc00048c6c7920a1488daf568366c")
            .await
            .unwrap();
        assert_eq!(
            request_line(&server.join().unwrap()),
            "GET /v1/evm/pools/eip155%3A8453%3A0x4a7af46bc8abc00048c6c7920a1488daf568366c HTTP/1.1"
        );
        assert_eq!(pool.aerodrome.unwrap()["gaugeLive"], true);

        let (base, server) = one_shot(fx!("token_native.json"));
        Client::new(base, "ponk_live_k")
            .unwrap()
            .evm_token_keyed(&crate::evm::native_token_id("bsc").unwrap())
            .await
            .unwrap();
        assert!(request_line(&server.join().unwrap()).starts_with("GET /v1/evm/tokens/eip155%3A56%3A0x0000"));
    }

    #[tokio::test]
    async fn the_bnb_board_reads_fee_tier_tvl_windows_farm_and_flags() {
        let (base, server) = one_shot(fx!("board_bsc.json"));
        let board = Client::public(base).unwrap().evm_pools("bsc", Some("pancakeswap_v3")).await.unwrap();
        assert_eq!(
            request_line(&server.join().unwrap()),
            "GET /public/evm/bsc/board?venue=pancakeswap_v3 HTTP/1.1"
        );
        assert!(board.ready());
        assert_eq!(board.chain.as_deref(), Some("bsc"));
        assert_eq!(board.status.as_ref().unwrap().stale, Some(false));
        let (v3, v2) = (&board.pools[0], &board.pools[1]);
        assert_eq!(v3.dex.as_deref(), Some("pancakeswap_v3"));
        assert_eq!(v3.address.as_deref(), Some(EVM_POOL));
        assert_eq!(v3.pair(), "USDT/USDC");
        assert_eq!((v3.fee_pct, v3.dynamic_fee, v3.bin_step), (Some(0.01), Some(false), Some(1)));
        assert!(v3.tvl.unwrap() > 1_000_000.0);
        assert_eq!(v3.tvl_source.as_deref(), Some("onchain"));
        let (volume, fees) = (v3.volume.as_ref().unwrap(), v3.fees.as_ref().unwrap());
        assert!(volume.h24.unwrap() > volume.h1.unwrap());
        assert!(fees.h24.unwrap() > 0.0);
        // A window with no reading is None, never 0.
        assert_eq!(fees.h4, None);
        let farm = v3.farm.as_ref().unwrap();
        assert_eq!((farm.token.as_deref(), farm.live), (Some("CAKE"), Some(true)));
        assert!(farm.apr_pct.is_some());
        let x = v3.x.as_ref().unwrap();
        assert_eq!(x.mint.as_deref(), Some("eip155:56:0x55d398326f99059ff775485246999027b3197955"));
        assert_eq!(x.decimals, Some(18));
        let now = v3.created_at.unwrap() + 86_400_000;
        assert!(v3.flags(now).is_empty());
        // Under an hour old is a flag.
        assert_eq!(v3.flags(v3.created_at.unwrap() + 60_000), vec!["under_1h_old"]);
        // PancakeSwap v2: full range, no farm, and a token off the list.
        assert!(v2.farm.is_none());
        assert_eq!(v2.bin_step, None);
        assert_eq!(v2.flags(v2.created_at.unwrap() + 86_400_000), vec!["unverified_token"]);
    }

    #[tokio::test]
    async fn a_dynamic_fee_v4_pool_has_no_fee_tier_and_a_hook_flag() {
        let (base, server) = one_shot(fx!("board_ethereum.json"));
        let board = Client::public(base).unwrap().evm_pools("ethereum", None).await.unwrap();
        assert_eq!(request_line(&server.join().unwrap()), "GET /public/evm/ethereum/board HTTP/1.1");
        let (hookless, dynamic) = (&board.pools[0], &board.pools[1]);
        let id = crate::evm::parse_evm_id(hookless.address.as_deref().unwrap()).unwrap();
        assert!(matches!(id.kind, crate::evm::EvmIdKind::V4Pool { .. }));
        let later = |p: &EvmPool| p.created_at.unwrap() + 86_400_000;
        // The zero address is a pool with no hook, so nothing is flagged.
        assert!(hookless.flags(later(hookless)).is_empty());
        assert_eq!(hookless.fee_pct, Some(0.0005));
        assert_eq!(dynamic.dynamic_fee, Some(true));
        assert_eq!(dynamic.fee_pct, None);
        assert_eq!(dynamic.fees.as_ref().unwrap().h24, None);
        let hook = dynamic.hooks.as_ref().unwrap();
        assert_eq!((hook.agent_eligible, hook.touches_lp_funds), (Some(false), Some(true)));
        assert_eq!(dynamic.flags(later(dynamic)), vec!["hook_not_agent_eligible"]);
        assert!(dynamic.data_insufficient[0].starts_with("fees:"));
    }

    #[tokio::test]
    async fn the_base_board_carries_aero_farms_and_gauge_facts() {
        let (base, _server) = one_shot(fx!("board_base.json"));
        let board = Client::public(base).unwrap().evm_pools("base", None).await.unwrap();
        assert_eq!(board.pools.len(), 2);
        for p in &board.pools {
            let farm = p.farm.as_ref().unwrap();
            assert_eq!((farm.token.as_deref(), farm.live), (Some("AERO"), Some(true)));
            assert!(board.aerodrome.iter().any(|f| f["key"].as_str() == p.key.as_deref()));
        }
    }

    #[tokio::test]
    async fn an_unread_chain_is_an_empty_board_not_an_error() {
        let (base, _server) = one_shot(
            r#"{"chain":"arbitrum","asOf":0,"servedAt":1794371669624,"pools":[],"ok":{},"status":{"lastError":"the first read of this chain has not completed yet"}}"#,
        );
        let board = Client::public(base).unwrap().evm_pools("arbitrum", None).await.unwrap();
        assert!(!board.ready());
        assert!(board.pools.is_empty());
        assert!(board.status.unwrap().last_error.unwrap().contains("first read"));
    }

    #[tokio::test]
    async fn pool_detail_and_the_gas_coin_token() {
        let (base, server) = one_shot(fx!("pool_v4.json"));
        let id = "eip155:1:0x000000000004444c5dc75cb358380d2e3de08a90:0x98316e8405502774a5d0a0761276b5d26505a8195c1905169864008d5e7a3eea";
        let pool = Client::public(base).unwrap().evm_pool(id).await.unwrap();
        assert_eq!(
            request_line(&server.join().unwrap()),
            format!("GET /public/evm/pools/{} HTTP/1.1", id.replace(':', "%3A"))
        );
        assert_eq!(pool.address.as_deref(), Some(id));
        assert!(pool.sqrt_price_x96.is_some());

        let (base, server) = one_shot(fx!("token_native.json"));
        let token = Client::public(base)
            .unwrap()
            .evm_token(&crate::evm::native_token_id("bsc").unwrap())
            .await
            .unwrap();
        assert!(request_line(&server.join().unwrap()).starts_with("GET /public/evm/tokens/eip155%3A56%3A0x0000"));
        assert_eq!((token.symbol.as_deref(), token.decimals), (Some("BNB"), Some(18)));
        assert_eq!(token.price_source.as_deref(), Some("chainlink"));
        assert!(token.price_usd.unwrap() > 0.0);
        assert!(crate::evm::parse_evm_id(token.mint.as_deref().unwrap()).unwrap().is_native());
    }

    #[tokio::test]
    async fn the_apis_sentence_is_the_error() {
        let (base, _server) = one_shot_status(
            422,
            r#"{"error":{"code":"unprocessable","message":"Solana is not read yet: EVM reads cover Arbitrum, Robinhood Chain, Ethereum, BNB Chain, Base","request_id":"r1"}}"#,
        );
        let err = Client::public(base).unwrap().evm_pools("solana", None).await.unwrap_err();
        let api = err.api().expect("an api error");
        assert_eq!(api.status, 422);
        assert!(api.message.starts_with("Solana is not read yet"), "{}", api.message);
        assert_eq!(api.request_id.as_deref(), Some("r1"));
        assert!(err.to_string().contains("Solana is not read yet"), "{err}");
    }

    #[tokio::test]
    async fn open_cost_reads_the_v1_quote_with_the_api_rates() {
        let (base, server) = one_shot(fx!("open_cost_v1.json"));
        let cost = Client::new(base, "ponk_live_k")
            .unwrap()
            .evm_open_cost("bsc", "pancakeswap_v3", Some(EVM_POOL), Some(true))
            .await
            .unwrap();
        let raw = server.join().unwrap();
        assert_eq!(
            request_line(&raw),
            format!("GET /v1/evm/bsc/open-cost?dex=pancakeswap_v3&pool={EVM_POOL_SEG}&stake=true HTTP/1.1")
        );
        assert!(has_key(&raw), "{raw}");
        assert_eq!(
            (cost.activation_fee_bps, cost.performance_fee_bps, cost.exit_fee_bps),
            (Some(150), Some(1500), Some(100))
        );
        assert_eq!((cost.exit_yield_fee_bps, cost.exit_swap_fee_bps), (Some(0), Some(20)));
        assert_eq!(cost.native_symbol.as_deref(), Some("BNB"));
        // Wei stays a string; the minimum is the reserve plus the gas budget.
        assert_eq!(cost.min_open_wei.as_deref(), Some("452200000000000"));
        assert_eq!(
            crate::evm::wei_to_native(cost.min_open_wei.as_deref().unwrap()).as_deref(),
            Some("0.0004522")
        );
        assert_eq!((cost.gas_usd.as_deref(), cost.native_usd.as_deref()), (Some("0.0560"), Some("680.65")));
    }

    #[tokio::test]
    async fn the_public_open_cost_needs_no_key_and_omits_what_was_not_set() {
        let (base, server) = one_shot(
            r#"{"chain":"bsc","dex":"pancakeswap_v3","pool":null,"native_symbol":"BNB","gas_wei":null,"gas_usd":null,"reserve_wei":null,"min_open_wei":null,"native_usd":null,"activation_fee_bps":100,"performance_fee_bps":800,"exit_fee_bps":100}"#,
        );
        let cost = Client::public(base)
            .unwrap()
            .evm_open_cost_public("bsc", "pancakeswap_v3", None, Some(false))
            .await
            .unwrap();
        assert_eq!(
            request_line(&server.join().unwrap()),
            "GET /public/evm/bsc/open-cost?dex=pancakeswap_v3&stake=false HTTP/1.1"
        );
        assert_eq!((cost.activation_fee_bps, cost.performance_fee_bps), (Some(100), Some(800)));
        // An unread chain quotes nothing rather than guessing.
        assert_eq!((cost.gas_wei, cost.min_open_wei), (None, None));
    }

    #[tokio::test]
    async fn create_evm_agent_sends_the_chain_the_pool_and_the_range_as_fractions() {
        let (base, server) = one_shot(fx!("agent.json"));
        let new = NewAgent::evm_range("bnb usdt", SOL_WALLET, "bsc", "pancakeswap_v3", EVM_POOL, 0.05, 0.05)
            .unwrap()
            .stake(true)
            .withdrawal_address(EVM_WITHDRAW)
            .dry_run(false);
        let agent = Client::new(base, "ponk_live_k").unwrap().create_evm_agent(&new).await.unwrap();
        let raw = server.join().unwrap();
        assert_eq!(request_line(&raw), "POST /v1/agents HTTP/1.1");
        assert!(has_key(&raw), "{raw}");
        assert_eq!(
            body_of(&raw),
            serde_json::json!({
                "name": "bnb usdt",
                "wallet_address": SOL_WALLET,
                "dex": "pancakeswap_v3",
                "strategy": "bin_rebalancer",
                "config": {
                    "kind": "bin_rebalancer",
                    "target_bin_width": 977,
                    "auto_compound": true,
                    "knobs": { "range_pct": { "down_pct": 0.05, "up_pct": 0.05 } },
                    "evm": { "stake": true }
                },
                "pool_address": EVM_POOL,
                "dry_run": false,
                "chain": "bsc",
                "withdrawal_address": EVM_WITHDRAW
            })
        );
        assert_eq!(agent.chain.as_deref(), Some("bsc"));
        assert_eq!(agent.origin.as_deref(), Some("api"));
        assert_eq!((agent.wallet_source.as_deref(), agent.mode.as_deref()), (Some("managed"), Some("auto")));
        // The rates an agent a key creates pays: 1.5% once, 15% of fees.
        assert_eq!((agent.activation_fee_bps, agent.managed_fee_bps), (Some(150), Some(1500)));
        assert_eq!(crate::evm::chain_of(agent.pool_address.as_deref().unwrap()), "bsc");
    }

    #[test]
    fn a_full_range_evm_agent_is_compound_and_hold() {
        let new = NewAgent::evm_full_range(
            "aero",
            SOL_WALLET,
            "base",
            "aerodrome_classic",
            "eip155:8453:0xf634058dc94e6bf8e828e27621320c423bc8b18e",
        )
        .stake(true)
        .dry_run(true);
        assert_eq!(
            serde_json::to_value(&new).unwrap(),
            serde_json::json!({
                "name": "aero",
                "wallet_address": SOL_WALLET,
                "dex": "aerodrome_classic",
                "strategy": "fee_collector",
                "config": {
                    "kind": "fee_collector", "min_total_pending_base_units": 0,
                    "auto_compound": true, "evm": { "stake": true }
                },
                "pool_address": "eip155:8453:0xf634058dc94e6bf8e828e27621320c423bc8b18e",
                "dry_run": true,
                "chain": "base"
            })
        );
        assert!(NewAgent::evm_range("x", "w", "bsc", "pancakeswap_v3", EVM_POOL, 5.0, 0.05).is_err());
    }

    #[test]
    fn a_solana_create_body_is_what_it_was() {
        let body = NewAgent::new("a", SOL_WALLET, "orca", "monitor_only", serde_json::json!({}))
            .pool_address("P")
            .dry_run(true);
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({
                "name": "a", "wallet_address": SOL_WALLET, "dex": "orca", "strategy": "monitor_only",
                "config": {}, "pool_address": "P", "dry_run": true
            })
        );
    }

    #[tokio::test]
    async fn create_evm_agent_refuses_before_sending_what_cannot_be_right() {
        // Nothing listens on this port: a request would be a transport error.
        let c = Client::new("http://127.0.0.1:9", "ponk_live_k").unwrap();
        let solana = NewAgent::new("a", SOL_WALLET, "orca", "monitor_only", serde_json::json!({})).pool_address("P");
        let adopt = NewAgent::evm_full_range("a", SOL_WALLET, "bsc", "pancakeswap_v2", EVM_POOL).position_address("X");
        let mut no_pool = NewAgent::evm_full_range("a", SOL_WALLET, "bsc", "pancakeswap_v2", EVM_POOL);
        no_pool.pool_address = None;
        for (agent, word) in [(solana, "chain must be"), (adopt, "position_address"), (no_pool, "pool_address")] {
            match c.create_evm_agent(&agent).await {
                Err(Error::InvalidArgument(m)) => assert!(m.contains(word), "{m}"),
                other => panic!("expected a refusal naming {word}, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn every_agent_carries_a_chain() {
        let (base, server) = one_shot(fx!("agent.json"));
        let agent = Client::new(base, "ponk_live_k").unwrap().get_agent(EVM_AGENT).await.unwrap();
        assert_eq!(request_line(&server.join().unwrap()), format!("GET /v1/agents/{EVM_AGENT} HTTP/1.1"));
        assert_eq!((agent.chain.as_deref(), agent.dex.as_deref()), (Some("bsc"), Some("pancakeswap_v3")));
        let solana: Agent = serde_json::from_str(r#"{"id":"a","chain":"solana","dex":"orca"}"#).unwrap();
        assert_eq!(solana.chain.as_deref(), Some("solana"));
    }

    #[tokio::test]
    async fn the_evm_wallet_view_is_wei_usd_and_the_mandate_status() {
        let (base, server) = one_shot(fx!("wallet.json"));
        let w = Client::new(base, "ponk_live_k").unwrap().agent_wallet(EVM_AGENT).await.unwrap();
        assert_eq!(request_line(&server.join().unwrap()), format!("GET /v1/agents/{EVM_AGENT}/wallet HTTP/1.1"));
        assert!(w.is_evm());
        assert_eq!((w.chain.as_deref(), w.native_symbol.as_deref()), (Some("bsc"), Some("BNB")));
        assert_eq!(w.address.as_deref(), Some("0x52908400098527886E0F7030069857D2E4169EE7"));
        assert_eq!(w.balance_wei.as_deref(), Some("150000000000000000"));
        assert_eq!(crate::evm::wei_to_native(w.balance_wei.as_deref().unwrap()).as_deref(), Some("0.15"));
        assert_eq!((w.balance_usd.as_deref(), w.native_usd.as_deref()), (Some("102.10"), Some("680.65")));
        assert_eq!(
            (w.withdrawal_address.as_deref(), w.mandate_status.as_deref()),
            (Some(EVM_WITHDRAW), Some("active"))
        );
        // The Solana fields are absent, not zero.
        assert_eq!((w.lamports, w.pubkey.as_deref()), (None, None));
        let solana: AgentWallet = serde_json::from_str(r#"{"pubkey":"7Q7w","lamports":5,"scope":"per_agent"}"#).unwrap();
        assert!(!solana.is_evm());
        assert_eq!((solana.lamports, solana.balance_wei), (Some(5), None));
    }

    #[tokio::test]
    async fn a_new_evm_wallet_has_no_mandate_yet() {
        let (base, server) = one_shot(fx!("wallet_new.json"));
        let made = Client::new(base, "ponk_live_k").unwrap().create_agent_wallet(EVM_AGENT).await.unwrap();
        assert_eq!(request_line(&server.join().unwrap()), format!("POST /v1/agents/{EVM_AGENT}/wallet HTTP/1.1"));
        assert_eq!(made.address.as_deref(), Some("0x52908400098527886E0F7030069857D2E4169EE7"));
        assert_eq!((made.chain.as_deref(), made.native_symbol.as_deref()), (Some("bsc"), Some("BNB")));
        assert_eq!(made.mandate_status, None);
        assert_eq!(made.min_open_wei.as_deref(), Some("452200000000000"));
    }

    #[tokio::test]
    async fn the_mandate_names_its_chain() {
        let (base, server) = one_shot(fx!("mandate.json"));
        let m = Client::new(base, "ponk_live_k").unwrap().agent_mandate(EVM_AGENT).await.unwrap();
        assert_eq!(request_line(&server.join().unwrap()), format!("GET /v1/agents/{EVM_AGENT}/mandate HTTP/1.1"));
        assert_eq!((m.chain.as_deref(), m.status.as_deref()), (Some("bsc"), Some("active")));
        assert_eq!(m.withdrawal_address.as_deref(), Some(EVM_WITHDRAW));
        assert_eq!(m.max_action_value_usd, None);
    }

    #[tokio::test]
    async fn an_evm_position_is_in_ticks_and_a_full_range_one_has_none() {
        let (base, server) = one_shot(fx!("position.json"));
        let p = Client::new(base, "ponk_live_k").unwrap().agent_position(EVM_AGENT).await.unwrap();
        assert_eq!(request_line(&server.join().unwrap()), format!("GET /v1/agents/{EVM_AGENT}/position HTTP/1.1"));
        assert_eq!(
            (p.lower_bin_id, p.upper_bin_id, p.active_bin_id, p.bin_step),
            (Some(-498), Some(478), Some(-10), Some(1))
        );
        assert_eq!((p.chain.as_deref(), p.staked, p.is_full_range), (Some("bsc"), Some(true), Some(false)));
        assert_eq!(p.current_price.as_deref(), Some("0.999006"));
        let full: AgentPosition = serde_json::from_str(fx!("position_full_range.json")).unwrap();
        assert_eq!(full.is_full_range, Some(true));
        assert_eq!((full.lower_bin_id, full.bin_step, full.current_price), (None, None, None));
        assert_eq!(full.chain.as_deref(), Some("base"));
    }

    #[tokio::test]
    async fn evm_performance_is_usd_with_fractions_and_the_farm_block() {
        let (base, server) = one_shot(fx!("performance.json"));
        let perf = Client::new(base, "ponk_live_k").unwrap().agent_performance(EVM_AGENT).await.unwrap();
        assert_eq!(
            request_line(&server.join().unwrap()),
            format!("GET /v1/agents/{EVM_AGENT}/performance HTTP/1.1")
        );
        // Fractions: 0.0162 is +1.62%.
        assert_eq!((perf.pnl_pct, perf.drawdown_pct), (Some(0.0162), Some(0.0069)));
        assert_eq!((perf.pnl_usd.as_deref(), perf.cost_basis_usd.as_deref()), (Some("1.62"), Some("100.00")));
        let farm = perf.farm_rewards.as_ref().unwrap();
        assert_eq!((farm.token.as_deref(), farm.pending_amount.as_deref()), (Some("CAKE"), Some("0.412000")));
        assert_eq!((farm.pending_usd.as_deref(), farm.harvested_usd.as_deref()), (Some("0.74"), Some("1.10")));
        assert_eq!((farm.staked, farm.apr_pct, farm.apr_basis.as_deref()), (Some(true), Some(8.2), Some("position")));
        assert_eq!(perf.figures_unavailable, None);
        assert!(perf.pnl_note.as_deref().unwrap().starts_with("Position value"));

        let unread: AgentPerformance = serde_json::from_str(fx!("performance_unread.json")).unwrap();
        assert_eq!((unread.current_value_usd, unread.pnl_usd, unread.pnl_pct), (None, None, None));
        assert_eq!(unread.figures_unavailable.as_deref(), Some("The BNB Smart Chain RPC did not answer."));
        assert_eq!(unread.farm_rewards.unwrap().apr_basis, None);
        // A Solana agent has no farm block at all.
        let solana: AgentPerformance = serde_json::from_str(r#"{"pnl_usd":"1"}"#).unwrap();
        assert!(solana.farm_rewards.is_none());
    }

    #[tokio::test]
    async fn evm_decisions_and_value_history_use_the_same_routes() {
        let (base, server) = one_shot(r#"{"state":"healthy_no_action","decisions":[]}"#);
        let d = Client::new(base, "ponk_live_k").unwrap().agent_decisions(EVM_AGENT, Some(6), None).await.unwrap();
        assert_eq!(
            request_line(&server.join().unwrap()),
            format!("GET /v1/agents/{EVM_AGENT}/decisions?hours=6 HTTP/1.1")
        );
        assert_eq!(d["state"], "healthy_no_action");
        let (base, server) = one_shot(fx!("value_history.json"));
        let h = Client::new(base, "ponk_live_k").unwrap().agent_value_history(EVM_AGENT, Some("24h")).await.unwrap();
        assert_eq!(
            request_line(&server.join().unwrap()),
            format!("GET /v1/agents/{EVM_AGENT}/value-history?range=24h HTTP/1.1")
        );
        assert_eq!(h.bucket_secs, Some(900));
        // A bucket with no reading is null, never filled in.
        assert!(h.points[1]["value_usd"].is_null());
        assert_eq!(h.points[2]["value_usd"], 101.2);
    }

    #[tokio::test]
    async fn positions_list_solana_and_evm_rows_together() {
        let (base, server) = one_shot(fx!("positions.json"));
        let rows = Client::new(base, "ponk_live_k").unwrap().list_positions().await.unwrap();
        assert_eq!(request_line(&server.join().unwrap()), "GET /v1/positions HTTP/1.1");
        let (sol, evm) = (&rows[0], &rows[1]);
        assert_eq!((sol.chain.as_deref(), evm.chain.as_deref()), (Some("solana"), Some("bsc")));
        // A Solana row's raw is a number, an EVM row's a string: both decode.
        assert_eq!(sol.fees_claimable_x.as_ref().unwrap().raw, Some(12_345));
        assert_eq!(evm.fees_claimable_x.as_ref().unwrap().raw, Some(210_000_000_000_000_000));
        // Past what a JSON number or a u64 can hold.
        assert_eq!(evm.fees_claimable_y.as_ref().unwrap().raw, Some(u128::MAX));
        assert_eq!(evm.dex.as_deref(), Some("pancakeswap_v3"));
        assert_eq!(evm.agent_id.as_deref(), Some(EVM_AGENT));
        assert_eq!(evm.pnl_source.as_deref(), Some("evm_runtime"));
        assert_eq!(crate::evm::chain_of(evm.token_x.as_deref().unwrap()), "bsc");
        assert_eq!((evm.staked, evm.farm_rewards_usd), (Some(true), Some(1.84)));
        assert_eq!(evm.farm_rewards.as_ref().unwrap().token.as_deref(), Some("CAKE"));
        assert_eq!((evm.deposited_usd, evm.bin_step, evm.is_full_range), (Some(100.0), Some(1), Some(false)));
        assert_eq!(evm.fee_apr_pct, None);
    }

    #[test]
    fn a_base_unit_amount_that_is_not_a_whole_number_is_a_decode_error() {
        assert!(serde_json::from_str::<TokenAmount>(r#"{"raw":"1.5","decimals":18}"#).is_err());
        assert!(serde_json::from_str::<TokenAmount>(r#"{"raw":true,"decimals":18}"#).is_err());
        let absent: TokenAmount = serde_json::from_str(r#"{"decimals":18}"#).unwrap();
        assert_eq!(absent.raw, None);
        let null: TokenAmount = serde_json::from_str(r#"{"raw":null,"decimals":18}"#).unwrap();
        assert_eq!(null.raw, None);
    }

    #[tokio::test]
    async fn pause_resume_and_stake_on_an_evm_agent() {
        for (pause, word) in [(true, "pause"), (false, "resume")] {
            let (base, server) = one_shot(fx!("agent.json"));
            let c = Client::new(base, "ponk_live_k").unwrap();
            let agent = if pause { c.pause_agent(EVM_AGENT).await } else { c.resume_agent(EVM_AGENT).await }.unwrap();
            assert_eq!(
                request_line(&server.join().unwrap()),
                format!("POST /v1/agents/{EVM_AGENT}/{word} HTTP/1.1")
            );
            assert_eq!(agent.chain.as_deref(), Some("bsc"));
        }
        let (base, server) = one_shot(fx!("agent.json"));
        Client::new(base, "ponk_live_k").unwrap().set_stake_rewards(EVM_AGENT, false).await.unwrap();
        let raw = server.join().unwrap();
        assert_eq!(request_line(&raw), format!("PATCH /v1/agents/{EVM_AGENT}/config HTTP/1.1"));
        assert_eq!(body_of(&raw), serde_json::json!({ "evm": { "stake": false } }));
    }

    #[tokio::test]
    async fn an_evm_exit_returns_the_real_amounts() {
        let (base, server) = one_shot(fx!("exit.json"));
        let out = Client::new(base, "ponk_live_k").unwrap().exit_agent(EVM_AGENT, None).await.unwrap();
        let raw = server.join().unwrap();
        assert_eq!(request_line(&raw), format!("POST /v1/agents/{EVM_AGENT}/exit HTTP/1.1"));
        assert_eq!(body_of(&raw), serde_json::json!({}));
        assert_eq!((out.chain.as_deref(), out.status.as_deref(), out.lamports), (Some("bsc"), Some("completed"), Some(0)));
        assert_eq!(out.destination.as_deref(), Some(EVM_WITHDRAW));
        assert_eq!(out.amount_wei.as_deref(), Some("149000000000000000"));
        assert_eq!(crate::evm::wei_to_native(out.amount_wei.as_deref().unwrap()).as_deref(), Some("0.149"));
        assert_eq!(out.tx_hashes.len(), 2);
        assert_eq!(out.signature.as_ref(), out.tx_hashes.last());
        let (token, native) = (&out.received[0], &out.received[1]);
        assert_eq!(token.amount.as_deref(), Some("50120000000000000000"));
        assert_eq!(token.tx_hash.as_ref(), out.tx_hashes.first());
        assert!(!crate::evm::parse_evm_id(token.token.as_deref().unwrap()).unwrap().is_native());
        assert!(crate::evm::parse_evm_id(native.token.as_deref().unwrap()).unwrap().is_native());
        assert_eq!(native.amount, out.amount_wei);
        assert!(out.sentence.unwrap().contains("reached your withdrawal address"));

        let running: Withdrawal = serde_json::from_str(fx!("exit_incomplete.json")).unwrap();
        assert_eq!(running.status.as_deref(), Some("incomplete"));
        assert_eq!((running.signature, running.amount_wei), (None, None));
        assert!(running.tx_hashes.is_empty() && running.received.is_empty());
        assert!(running.sentence.unwrap().contains("keeps running the exit by itself"));
    }

    #[tokio::test]
    async fn an_evm_withdraw_uses_the_same_route_and_a_refusal_is_a_sentence() {
        let (base, server) = one_shot(fx!("exit.json"));
        let out = Client::new(base, "ponk_live_k").unwrap().withdraw(EVM_AGENT, None).await.unwrap();
        let raw = server.join().unwrap();
        assert_eq!(request_line(&raw), format!("POST /v1/agents/{EVM_AGENT}/withdraw HTTP/1.1"));
        assert_eq!(body_of(&raw), serde_json::json!({}));
        assert_eq!(out.chain.as_deref(), Some("bsc"));

        let (base, _server) = one_shot_status(
            422,
            r#"{"error":{"code":"unprocessable","message":"This agent has an open position. Exit it to take everything out."}}"#,
        );
        let err = Client::new(base, "ponk_live_k").unwrap().withdraw(EVM_AGENT, None).await.unwrap_err();
        assert!(err.api().unwrap().message.contains("Exit it"));

        // A Solana withdrawal reads as it did.
        let solana: Withdrawal = serde_json::from_str(r#"{"signature":"5vJz","lamports":1500000000,"pnl":null}"#).unwrap();
        assert_eq!((solana.lamports, solana.chain, solana.amount_wei), (Some(1_500_000_000), None, None));
        assert!(solana.received.is_empty() && solana.tx_hashes.is_empty());
    }

    #[tokio::test]
    async fn an_evm_plan_states_dollars_and_chains() {
        let (base, server) = one_shot(fx!("plan.json"));
        let plan = Client::new(base, "ponk_live_k")
            .unwrap()
            .copilot_evm_plan("$100 in bnb and $50 in ethereum")
            .await
            .unwrap();
        let raw = server.join().unwrap();
        assert_eq!(request_line(&raw), "POST /copilot/evm/plans HTTP/1.1");
        assert!(has_key(&raw), "{raw}");
        assert_eq!(body_of(&raw), serde_json::json!({ "text": "$100 in bnb and $50 in ethereum" }));
        assert_eq!((plan.state.as_deref(), plan.total_usd.as_deref()), (Some("ready"), Some("150.00")));
        assert_eq!(plan.chains(), vec!["bsc", "ethereum"]);
        let bsc = &plan.funding_by_chain[0];
        assert_eq!(
            (bsc.amount_usd.as_deref(), bsc.amount_native.as_deref(), bsc.native_symbol.as_deref()),
            (Some("100.00"), Some("0.146918"), Some("BNB"))
        );
        let legs = plan.legs();
        assert_eq!(legs.len(), 1);
        let leg = legs[0];
        assert_eq!((leg.dex.as_deref(), leg.pool_address.as_deref()), (Some("pancakeswap_v3"), Some(EVM_POOL)));
        assert_eq!(
            (leg.fund_usd.as_deref(), leg.fund_native.as_deref(), leg.fund_native_wei.as_deref()),
            (Some("100.00"), Some("0.146918"), Some("146918000000000000"))
        );
        assert_eq!((leg.deploy_usd.as_deref(), leg.range_pct), (Some("99.69"), Some(5.0)));
        assert_eq!(
            leg.config.as_ref().unwrap(),
            &crate::evm::range_config(0.05, 0.05, "bin_rebalancer", None).unwrap()
        );
        // The key's own rates, in the server's sentence.
        let fees = plan.fees.as_deref().unwrap();
        assert!(fees.contains("1.5%") && fees.contains("15%"), "{fees}");
        // A share under the minimum says what works instead.
        let eth = &plan.funding_by_chain[1];
        assert!(eth.legs.is_empty());
        assert!(eth.refusal.as_deref().unwrap().starts_with("$50 is not enough for one Ethereum pool"));
        assert_eq!(eth.minimum_usd.as_deref(), Some("320"));
        let alt = eth.alternative.as_ref().unwrap();
        assert_eq!((alt.kind.as_deref(), alt.chain.as_deref()), (Some("same_pair_on_chain"), Some("base")));
        assert!(alt.plan_id.is_some());
        assert_eq!(plan.dropped[0].chain.as_deref(), Some("ethereum"));
    }

    #[tokio::test]
    async fn a_refused_evm_plan_is_an_answer_not_an_error() {
        let (base, _server) = one_shot(
            r#"{"id":"p","state":"refused","text":"0.5 bnb in bnb pools","refusal":{"code":"coin_amount","message":"Say the amount in dollars."},"funding_by_chain":[],"fees":"f"}"#,
        );
        let plan = Client::new(base, "ponk_live_k").unwrap().copilot_evm_plan("0.5 bnb in bnb pools").await.unwrap();
        assert_eq!(plan.state.as_deref(), Some("refused"));
        assert_eq!(plan.refusal.unwrap()["code"], "coin_amount");
        assert!(plan.funding_by_chain.is_empty());
    }

    #[tokio::test]
    async fn an_evm_plan_is_read_and_started() {
        let pid = "0190a1b2-aaaa-7000-8000-0000000000aa";
        let (base, server) = one_shot(fx!("plan.json"));
        Client::new(base, "ponk_live_k").unwrap().copilot_evm_get_plan(pid).await.unwrap();
        assert_eq!(request_line(&server.join().unwrap()), format!("GET /copilot/evm/plans/{pid} HTTP/1.1"));

        let (base, server) = one_shot(fx!("plan_started.json"));
        let started = Client::new(base, "ponk_live_k").unwrap().copilot_evm_start(pid).await.unwrap();
        let raw = server.join().unwrap();
        assert_eq!(request_line(&raw), format!("POST /copilot/evm/plans/{pid}/start HTTP/1.1"));
        assert!(has_key(&raw), "{raw}");
        assert_eq!(started.state.as_deref(), Some("started"));
        assert_eq!(started.fleet_id.as_deref(), Some("0190a1b2-cccc-7000-8000-0000000000cc"));
        let (made, refused) = (&started.agents[0], &started.agents[1]);
        assert_eq!((made.agent_id.as_deref(), made.created), (Some(EVM_AGENT), Some(true)));
        assert_eq!((made.fund_native.as_deref(), made.native_symbol.as_deref()), (Some("0.146918"), Some("BNB")));
        assert_eq!((refused.agent_id.as_deref(), refused.created), (None, Some(false)));
        assert!(refused.refusal.as_deref().unwrap().contains("token list"));
        // The server's link is the one this crate builds.
        assert_eq!(started.sign_urls, vec![crate::evm::fund_link(EVM_AGENT, Some("bsc")).unwrap()]);
    }

    #[tokio::test]
    async fn the_evm_fleet_says_what_each_agent_needs() {
        let (base, server) = one_shot(fx!("fleet.json"));
        let fleet = Client::new(base, "ponk_live_k").unwrap().evm_fleet().await.unwrap();
        let raw = server.join().unwrap();
        assert_eq!(request_line(&raw), "GET /agents/evm/fleet HTTP/1.1");
        assert!(has_key(&raw), "{raw}");
        let (ready, new) = (&fleet.agents[0], &fleet.agents[1]);
        assert_eq!((ready.agent_id.as_deref(), ready.chain.as_deref()), (Some(EVM_AGENT), Some("bsc")));
        assert_eq!((ready.needs.as_deref(), ready.mandate_status.as_deref()), (Some("nothing"), Some("active")));
        assert_eq!((new.chain.as_deref(), new.address.as_deref(), new.mandate_status.as_deref()), (Some("base"), None, None));
        assert_eq!(new.needs.as_deref(), Some("authorize_and_fund"));
        let agents: Vec<crate::evm::FundLinkAgent> = fleet
            .agents
            .iter()
            .map(|a| crate::evm::FundLinkAgent::new(a.agent_id.clone().unwrap()).chain(a.chain.clone().unwrap()))
            .collect();
        assert_eq!(fleet.sign_urls, crate::evm::fund_links(&agents, false));
        assert_eq!(fleet.fund_page.as_deref(), Some("https://ponk.exchange/agents/fund"));
    }

    /// Opt in, read only, no key: `PONK_LIVE_TEST=1 cargo test live_evm -- --ignored --nocapture`
    /// lists pools on BNB Chain and Ethereum through the public route.
    #[tokio::test]
    #[ignore = "reads the live public pool boards; set PONK_LIVE_TEST=1"]
    async fn live_evm_boards_answer() {
        if std::env::var("PONK_LIVE_TEST").as_deref() != Ok("1") {
            eprintln!("skipped: set PONK_LIVE_TEST=1 to read the live boards");
            return;
        }
        let c = Client::public(DEFAULT_BASE_URL).unwrap();
        for chain in ["bsc", "ethereum"] {
            let board = c.evm_pools(chain, None).await.unwrap();
            assert_eq!(board.chain.as_deref(), Some(chain));
            assert!(board.ready(), "{:?}", board.status);
            assert!(!board.pools.is_empty());
            let mut venues = std::collections::BTreeMap::new();
            for p in &board.pools {
                let id = crate::evm::parse_evm_id(p.address.as_deref().unwrap()).unwrap();
                assert_eq!(id.chain, chain);
                let dex = p.dex.as_deref().unwrap();
                assert!(crate::evm::venue_chains(dex).contains(&chain), "{dex}");
                *venues.entry(dex.to_string()).or_insert(0u32) += 1;
            }
            let fees = |p: &EvmPool| p.fees.as_ref().and_then(|f| f.h24).unwrap_or(0.0);
            let top = board.pools.iter().max_by(|a, b| fees(a).total_cmp(&fees(b))).unwrap();
            println!(
                "{chain}: {} pools {venues:?}; most LP fees in 24h: {} on {}, fee tier {}, TVL ${:.0}, fees 24h ${:.0}, farm {}",
                board.pools.len(),
                top.pair(),
                top.dex.as_deref().unwrap_or("-"),
                match (top.dynamic_fee, top.fee_pct) {
                    (Some(true), _) => "dynamic".to_string(),
                    (_, Some(f)) => format!("{f}%"),
                    _ => "-".to_string(),
                },
                top.tvl.unwrap_or(0.0),
                fees(top),
                top.farm.as_ref().map(|f| format!("{:?} live={:?}", f.token, f.live)).unwrap_or_else(|| "none".into()),
            );
        }
    }
}
