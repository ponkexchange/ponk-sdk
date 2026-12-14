"""A thin client for the ponk public API.

One method per endpoint, no dependencies beyond the standard library, and no
behaviour of its own: it builds the request, sends it, maps the error envelope
to an exception and parses the body into the types in `ponk.models`. It never
computes, rounds or fills in a number the server did not send.

    from ponk import PonkClient

    ponk = PonkClient(api_key="ponk_live_...")
    me = ponk.whoami()
    for agent in ponk.list_agents():
        print(agent.name, agent.status)

What a key cannot do, by construction rather than by configuration:

* It cannot sign with your connected wallet. Non-custodial actions still need
  your signature in the app; this client can read their state, not produce it.
* It cannot create a custody mandate. A mandate is a wallet signature over an
  exact canonical text, and it can only be produced in the ponk app with your
  wallet connected. Once one exists for an agent, a `trade` key CAN use it:
  `set_autonomous(agent_id, True)` turns autonomous signing on under that
  existing, unexpired mandate (the agent must have its own managed wallet),
  and `set_autonomous(agent_id, False)` turns it off, which is always allowed.
  The server refuses a request that carries a `grant`, so this client never
  sends one.
* `compound`, `withdraw`, `exit` and `agent_wallet` act on the isolated wallet
  an autonomous agent owns. A self-custody agent has no such wallet, so those
  four do not apply to it.

Withdrawals and exits have no destination parameter and cannot be given one.
The server locks the destination to the wallet that owns the agent.

Fleets: many agents in one call
-------------------------------

`create_agents` creates many agents (each with its own wallet),
`fund_prepare` returns the UNSIGNED transfers that fund them all from your
wallet in as few transactions as fit (ten agents, one signature), `iter_fleet`
reads every agent with its wallet, mandate and value, and `exit_agents` /
`withdraw_agents` close them all at once. The funding transfers are signed by
your wallet on ponk.exchange (`FundPlan.sign_urls`) or in wallet software you
control; this client never signs and never asks for a private key.

The mandate expires, and that is the failure to design for
---------------------------------------------------------

A mandate carries a hard expiry, and the grant the app asks you to sign runs
365 days by default (30, 90 or 180 when you pick them). Lapsing is a pure clock fact: no transaction and nothing on
chain marks it. The agent keeps running and every signature it asks for is
denied, so what you see from here is an agent that quietly stopped
compounding, claiming and recentering with its funds still deployed. The
symptom is silence, not an exception. Four consequences for your code:

* A fund call can return a receipt and still have done nothing. `compound`
  raises only on an HTTP error, and a mandate denial is not one: it lands as
  HTTP 200 carrying a FAILED receipt. Read `ActionReceipt.status`,
  `action_status` and `error_message`, and read `signature is None` as
  "nothing reached the chain". Never read the absence of an exception as
  success.
* Read the expiry, do not infer it. `agent_mandate(agent_id)` returns the
  live mandate with `expires_at`, `status` (`active` or `expired`) and a
  server-computed `seconds_remaining` that goes negative once it has lapsed.
  It raises `PonkNotFoundError` when the agent has no mandate at all.
  `mandates()` reads every autonomous agent's mandate at once, the ones that
  need renewing first, with the one link that renews them all. ponk also
  reminds at 7 days, 2 days and on expiry (`mandate_expiring` and
  `mandate_expired` notifications, which a webhook registered from a
  signed-in session receives).
* Turning autonomy off does not revoke the mandate. `set_autonomous(id,
  False)` stops autonomous signing but leaves the mandate in place, so a
  later `set_autonomous(id, True)` re-arms it for as long as it is unexpired.
  Revoking the mandate itself is done in the app.
* A lapsed mandate can never trap your funds. `withdraw` and `exit` are
  user-initiated and deliberately bypass the mandate, so both keep working
  after it expires. Renewing it needs a fresh wallet signature in the app.

Perpetuals on Hyperliquid
-------------------------

A Perpetuals agent is one typed trade: `create_perp_agent(coin="BTC",
direction="long", leverage=3, capital_usd=500, stop_loss_pct=3)`. The server
builds the ticket from live prices and refuses one its gates refuse, with a
sentence. Leverage goes up to the market's own maximum. Above 10x the server
asks for the sentence "I understand a gap can liquidate me", typed by the
user after reading the warnings, as `confirmation_text`; it acknowledges
every warning of that trade. At 10x or less, a stop that leaves liquidation
closer than twice its own distance (the stop-room warning) is acknowledged
with the agent's name instead (`ponk.perpetuals.confirmation_ask` says
which). Break-even and the trailing stop are on unless `break_even=False`
or `trail=False`; `trail_fraction` sets the trail distance. The preview is the authority on whether it is needed
(`needs_confirmation`, `confirmation_warnings`), and the preview and the new
agent carry everything the confirm step warns about in `warnings`. A stop
at or past the liquidation price is refused, naming a stop that would work;
the user's stop is never loosened and Liquidation Guard never moves it
(the guard places a stop of its own only when the user's would fire too
close to liquidation or past it, keeps one, moves only its own, and cancels
it once the user's stop fires first with room again); once the trade is in profit the
agent moves the stop to break-even and then trails it, only ever toward
profit. An entry held by `perp_entry_needs_acknowledgement` is
acknowledged with `perp_acknowledge`, with what the user typed. A key
creates the agent and can preview, close, tighten the stop, pause, resume and
exit it, but the agent trades nothing until its owner authorizes it in the
app with their wallet and funds its Hyperliquid account: that authorization
and that funding are wallet signatures, which a key never makes. Practice
mode (`practice=True`) runs on live mainnet prices with a practice balance
and sends nothing.
"""

from __future__ import annotations

import json
import re
import socket
import urllib.error
import urllib.parse
import urllib.request
from typing import Any, Callable, Dict, Iterator, List, Mapping, Optional, Sequence, Union

from ._version import __version__
from .errors import PonkError, PonkTransportError, error_from_response
from . import evm as _evm
from . import perpetuals as _perp
from .models import (  # 0.22.0
    PayAgent,
    PayResult,
    Payment,
    PreparedSwap,
    SwapQuote,
    SwapStatus,
    WalletNetwork,
    WalletPortfolio,
)
from .models import (  # 0.21.0
    ExitFeeQuote,
    ExitSnapshot,
    Hedge,
    HedgePreview,
    HedgeSet,
    OrderRule,
    OrderRules,
    PerpRules,
    PerpSolDeposit,
    PerpSolFundingQuote,
    PerpSolFundingSent,
    PerpSolPayout,
    PositionCloseCard,
    RulesCheck,
    RulesSaved,
)
from .models import (  # 0.18.0, Perpetuals
    PerpAccount,
    PerpAgent,
    PerpAgentRow,
    PerpBoard,
    PerpBook,
    PerpCandles,
    PerpCreated,
    PerpDecision,
    PerpExit,
    PerpExitCard,
    PerpOrderBook,
    PerpResults,
    PerpFleetPlan,
    PerpFleetStop,
    PerpFundingHistory,
    PerpLedger,
    PerpMarketRead,
    PerpOwnerAnswer,
    PerpAcknowledged,
    PerpParse,
    PerpPreview,
    PerpSaid,
    PerpWallet,
    PerpWalletPnl,
)
from .models import (  # 0.17.0
    AgentPositions,
    Registry,
    WalletHistory,
)
from .models import (  # 0.16.0
    CallersBoard,
    CallsFeed,
    FeedPrefs,
    WeeklyRecap,
)
from .models import (  # 0.15.0
    EvmBoard,
    EvmChains,
    EvmFleet,
    EvmOpenCost,
    EvmPlan,
    EvmPool,
    EvmToken,
)
from .models import (
    FollowState,
    MyFollowing,
    PeopleBoard,
    PeopleList,
    PersonPositions,
    Privacy,
    Profile,
    SocialFeed,
    StreamEvent,
    TopCalls,
    TrackedLps,
    WalletPnl,
    XAccountCard,
    CopilotFleet,
    CopilotFleetSummary,
    CopilotParse,
    CopilotPlan,
    CopilotStart,
    ActionLog,
    AgentsActivity,
    CuratedWallets,
    PonkillionairesWeek,
    WalletActivity,
    WalletFeed,
    WalletSource,
    XCallers,
    XDirectory,
    XFeed,
    XSource,
    XToken,
    XTrending,
    ActionReceipt,
    Agent,
    AgentPerformance,
    AgentPosition,
    AgentWallet,
    AutonomousState,
    CreatorDashboard,
    Follow,
    Follows,
    HandleCheck,
    Health,
    Leaderboard,
    LinkRevoked,
    Mandate,
    Mandates,
    PeopleSearch,
    Recommendations,
    MyPoints,
    PointsLeaderboard,
    PonkPerks,
    PoolHistory,
    PoolSnapshot,
    Position,
    PublicAgent,
    PublicLink,
    PublicReferral,
    RangeCost,
    Referral,
    ValueHistory,
    WhoAmI,
    Withdrawal,
    ExitSwapLeg,
    ExitToSol,
    AgentProof,
    AgentWalletCreated,
    FeeEvent,
    FeeSummary,
    Fleet,
    FleetBatch,
    FleetRow,
    FundPlan,
    Notification,
    NotifySettings,
    Portfolio,
    PortfolioHistory,
    Preset,
    RangeHistory,
    ReadAll,
    RebalanceReceipt,
    Recommendation,
    RiskEvent,
    Transaction,
    UnreadCount,
    OrderPlan,
    JupiterChallenge,
    JupiterSession,
    DepositCraft,
    OrderCreated,
    OrderCancel,
    OrderBatch,
    FollowStatus,
    CopyFollows,
    CopyLog,
    CopyReferralOffer,
    CopyReferralAttach,
    BatchResult,
    Prepared,
    MarkedTx,
    StrandedPositions,
    CallPreview,
    Call,
    PushSettings,
    PushTest,
    CardLook,
    LeaderboardPrivacy,
    AgentVisibility,
    LogsCleared,
    TelegramStatus,
    TelegramShared,
    PresetRank,
)

__all__ = [
    "PonkClient",
    "DEFAULT_BASE_URL",
    "DEFAULT_TIMEOUT",
    "DEFAULT_FUND_TIMEOUT",
    "limit_order",
    "tp_sl_order",
    "dca_order",
]

DEFAULT_BASE_URL = "https://ponk.exchange/api"

#: Read and control calls. Anything slower than this is a bug on the server.
DEFAULT_TIMEOUT = 30.0

#: compound, withdraw and exit send several transactions and wait for each
#: confirmation, so they get their own, longer timeout.
DEFAULT_FUND_TIMEOUT = 180.0

_USER_AGENT = "ponk-python/" + __version__


def _iter_sse(response: Any) -> Iterator[tuple]:
    """Parse a byte stream of Server-Sent Events into (event, data) frames.

    Follows the event-stream grammar: a blank line dispatches the frame just
    read, a line beginning with a colon is a comment (the 15s keep-alive),
    ``event:`` sets the name and every ``data:`` line appends to the payload.
    The default event name is ``message``. ``id`` and ``retry`` are ignored;
    this stream sends neither.
    """
    event = "message"
    data: List[str] = []
    for raw in response:
        line = raw.decode("utf-8", "replace").rstrip("\r\n")
        if not line:
            if data:
                yield event, "\n".join(data)
            event = "message"
            data = []
            continue
        if line[0] == ":":
            continue
        field, _, value = line.partition(":")
        if value[:1] == " ":
            value = value[1:]
        if field == "event":
            event = value
        elif field == "data":
            data.append(value)


class PonkClient:
    """Construct with the base URL and your API key.

    Args:
        api_key: a `ponk_live_...` secret from Settings, API keys. Leave it out
            to reach only the endpoints that need no key (`health`, `pool`,
            `range_cost`, `ponk_perks`); every other method will then get a
            401 from the server.
        session_token: a signed-in wallet session (Sign-In-With-Solana on
            ponk.exchange, `POST /auth/nonce` then `POST /auth/verify`). The
            copilot methods use it when present, otherwise the API key: a
            read-scope key can parse, plan, replay and read fleets, a
            trade-scope key can also start and stop them. Fleets started with
            a key pay the API fee; a wallet session pays the web fee.
        base_url: defaults to production. Point it elsewhere to test.
        timeout: seconds for read and control calls.
        fund_timeout: seconds for compound, withdraw and exit.
        opener: a `urllib.request.OpenerDirector` to send through, for a proxy
            or for tests.
    """

    def __init__(
        self,
        api_key: Optional[str] = None,
        base_url: str = DEFAULT_BASE_URL,
        *,
        session_token: Optional[str] = None,
        timeout: float = DEFAULT_TIMEOUT,
        fund_timeout: float = DEFAULT_FUND_TIMEOUT,
        opener: Optional[urllib.request.OpenerDirector] = None,
    ) -> None:
        self.base_url = base_url.rstrip("/")
        self.api_key = api_key
        self.session_token = session_token
        self.timeout = timeout
        self.fund_timeout = fund_timeout
        self._opener = opener or urllib.request.build_opener()

    # -- transport ---------------------------------------------------------

    def _request(
        self,
        method: str,
        path: str,
        *,
        body: Optional[Mapping[str, Any]] = None,
        params: Optional[Mapping[str, Any]] = None,
        timeout: Optional[float] = None,
        allow_statuses: tuple = (),
        headers: Optional[Mapping[str, str]] = None,
        session_only: bool = False,
        wallet_session: bool = False,
        no_auth: bool = False,
    ) -> Any:
        url = self.base_url + path
        if params:
            query = {k: v for k, v in params.items() if v is not None}
            if query:
                url = url + "?" + urllib.parse.urlencode(query)

        data = None
        extra_headers = headers
        headers = {"Accept": "application/json", "User-Agent": _USER_AGENT}
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            headers["Content-Type"] = "application/json"
        if no_auth:
            # The wallet data plane (`/dex/...`) is public and authenticates
            # nothing, so no credential is attached to it at all.
            pass
        elif wallet_session:
            # The app routes a wallet session reaches and an API key never
            # does (the server refuses a key there): this client's
            # session_token only, the key is never sent.
            if not self.session_token:
                raise PonkError(
                    "{0} {1} needs a wallet session, which an API key never "
                    "replaces: construct the client with session_token= (from "
                    "POST /auth/nonce then /auth/verify). Nothing was "
                    "sent.".format(method, path)
                )
            headers["Authorization"] = "Bearer " + self.session_token
        elif session_only:
            # The copilot routes: a wallet session when this client holds one,
            # otherwise the API key (read scope plans, trade scope starts).
            credential = self.session_token or self.api_key
            if not credential:
                raise PonkError(
                    "{0} {1} needs a wallet session or an API key: construct the "
                    "client with session_token= or api_key=. Nothing was "
                    "sent.".format(method, path)
                )
            headers["Authorization"] = "Bearer " + credential
        elif self.api_key:
            headers["Authorization"] = "Bearer " + self.api_key
        if extra_headers:
            headers.update(extra_headers)

        request = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with self._opener.open(request, timeout=timeout or self.timeout) as response:
                return _decode(response.read())
        except urllib.error.HTTPError as exc:  # a real response, non-2xx
            payload = _decode(exc.read())
            # A status the caller declared meaningful, carrying a real body
            # rather than the error envelope, is a result and not a failure.
            # `/health` answers 503 with the full report of what is down.
            if (
                exc.code in allow_statuses
                and isinstance(payload, Mapping)
                and "error" not in payload
            ):
                return payload
            raise error_from_response(exc.code, payload) from None
        except urllib.error.URLError as exc:
            raise PonkTransportError("{0} {1} failed: {2}".format(method, url, exc.reason)) from exc
        except socket.timeout as exc:
            raise PonkTransportError(
                "{0} {1} timed out after {2}s".format(method, url, timeout or self.timeout)
            ) from exc

    # -- public, no key required -------------------------------------------

    def health(self) -> Health:
        """`GET /health`. Whether the API and its database and RPC are up.

        A degraded API answers 503 with the full report of which component is
        down, and that report is the point of the call, so this returns it
        rather than raising. Check `status` (`ok` or `degraded`) and
        `checks.database.healthy` / `checks.helius.healthy`.
        """
        return Health.from_dict(self._request("GET", "/health", allow_statuses=(503,)))

    def pool(self, dex: str, address: str) -> PoolSnapshot:
        """`GET /pools/{dex}/{address}`. One pool, decoded from chain.

        `dex` is `meteora_dlmm`, `meteora_damm_v2`, `orca`, `ponk_clouds` or
        `raydium`. This route is rate limited per IP (a 429 raises
        `PonkRateLimitedError`): it spends the same RPC budget the live agents
        use. `sell_warning` and `mispricing_warning` on the result are advice
        to show beside the pool, never a refusal.
        """
        return PoolSnapshot.from_dict(
            self._request("GET", "/pools/{0}/{1}".format(_seg(dex), _seg(address)))
        )

    def range_cost(self, dex: str, address: str, bins: int) -> RangeCost:
        """`GET /pools/{dex}/{address}/range-cost?bins=N`. What a range costs.

        `bins` is the TOTAL width, centred on the active bin. The quote splits
        the SOL a wallet must hold before opening into the refundable position
        rent and the non-refundable bin-array rent plus signature fees, with
        the bin arrays that already exist probed on chain.

        Meteora DLMM only: any other `dex` raises `PonkUnprocessableError`
        rather than returning an approximation. `bins=0` raises
        `PonkBadRequestError`. A request wider than the venue allows is
        clamped, and `clamped` / `max_total_bins` on the result say so. Rate
        limited per IP, like `pool`.
        """
        return RangeCost.from_dict(
            self._request(
                "GET",
                "/pools/{0}/{1}/range-cost".format(_seg(dex), _seg(address)),
                params={"bins": bins},
            )
        )

    def registry(self) -> Registry:
        """`GET /public/registry`. What every chain and venue can do.

        The chains, the live product kinds with their owner actions, the
        capability ids, and every venue with its chains, geometry (`bins`,
        `ticks` or `pool_share`), farm and reward token, and its support
        matrix per chain: `supported`, `supported_no_ui`, `unsupported`,
        `inert` or `unknown` for each capability. Ask it instead of carrying
        your own venue list: `registry().supports_on("pancakeswap_infinity_bin",
        "bsc", "auto_compound")`. The same for every caller; it changes only
        on a deploy. No key needed.
        """
        return Registry.from_dict(self._request("GET", "/public/registry"))

    def wallet_history(self, address: str, range: Optional[str] = None) -> WalletHistory:
        """`GET /public/wallet/{address}/history?range=`. Any Solana wallet's LP
        value over time.

        Read from the priced readings of the positions ponk tracks for that
        wallet, each position counted once. A bucket where a position went
        unread is a gap (`value_usd` `None`), never a partial sum, and
        `incomplete_buckets` counts them. A wallet ponk never tracked has no
        line and `positions` 0. Value only: fees, closes and the calendar
        stay with the owner (`portfolio_history`). `range` is `24h`, `7d`,
        `30d`, `90d` or `all`. No key needed.
        """
        return WalletHistory.from_dict(
            self._request(
                "GET",
                "/public/wallet/{0}/history".format(_seg(address)),
                params={"range": range},
            )
        )

    def pool_history(
        self,
        dex: str,
        address: str,
        *,
        resolution: Optional[str] = None,
        buckets: Optional[int] = None,
        public: bool = True,
    ) -> PoolHistory:
        """`GET /public/pools/{dex}/{address}/history?resolution=&buckets=`.

        One pool's volume, fees, fee rate and TVL per bucket, with each
        field's source named in `sources` and the LVR edge where ponk measured
        it recently. `dex` is `meteora_dlmm`, `orca` or `raydium`; any other
        venue raises `PonkUnprocessableError`. `resolution` is `day` (default
        30 buckets, at most 90) or `hour` (default 48, at most 96); a count
        outside that raises `PonkBadRequestError`. The in-progress bucket is
        never served, and a bucket no source has a figure for is absent rather
        than zero.

        `public=False` reads the `/v1` twin, `GET /v1/pools/{dex}/{address}/history`:
        the same body, on the API key's budget instead of the per-IP limit.
        """
        prefix = "/public/pools" if public else "/v1/pools"
        return PoolHistory.from_dict(
            self._request(
                "GET",
                "{0}/{1}/{2}/history".format(prefix, _seg(dex), _seg(address)),
                params={"resolution": resolution, "buckets": buckets},
            )
        )

    def ponk_perks(self, wallet_address: str) -> PonkPerks:
        """`GET /public/ponk/perks/{address}`. What fees a wallet pays.

        Reads only the wallet's public $PONK balance. Works for any wallet, no
        key and no signature.
        """
        return PonkPerks.from_dict(
            self._request("GET", "/public/ponk/perks/{0}".format(_seg(wallet_address)))
        )

    def leaderboard(
        self, window: Optional[str] = None, *, chains: Optional[Sequence[str]] = None
    ) -> Leaderboard:
        """`GET /public/agents-leaderboard?window=&chains=`. Top Ponkillionaires.

        Every agent its owner chose to share, ranked against holding. `window`
        is `24h`, `7d`, `30d` or `all` (server default when omitted). No key
        needed; rate limited per IP. Each row carries `copy`, so a row can be
        copied with `copy_agent` without a second read.

        `chains` is a list of chain ids (`solana`, `ethereum`, `arbitrum`,
        `base`, `bsc`, `robinhood`, `elysium`) or `"all"`; `None` is every chain. Under a
        filter the rows on other chains are dropped, `rank` is numbered again
        from 1 and `totals` are the totals of the rows kept. The answer's
        `chains` says which chains it covers.
        """
        return Leaderboard.from_dict(
            self._request(
                "GET",
                "/public/agents-leaderboard",
                params={"window": window, "chains": _chains_param(chains)},
            )
        )

    def public_agent(self, slug: str) -> PublicAgent:
        """`GET /public/agents/{slug}`. A shared agent's public profile.

        No key needed. Raises `PonkNotFoundError` for an unknown slug; a slug
        whose owner stopped sharing it answers 410, raised as `PonkAPIError`.
        """
        return PublicAgent.from_dict(
            self._request("GET", "/public/agents/{0}".format(_seg(slug)))
        )

    def public_agent_value_history(self, slug: str, range: Optional[str] = None) -> ValueHistory:
        """`GET /public/agents/{slug}/value-history?range=`. The profile's chart.

        `range` is `24h`, `7d`, `30d` or `all`. A link that hides USD answers
        404, because every point is a dollar figure. No key needed.
        """
        return ValueHistory.from_dict(
            self._request(
                "GET",
                "/public/agents/{0}/value-history".format(_seg(slug)),
                params={"range": range},
            )
        )

    def public_points_leaderboard(
        self, limit: Optional[int] = None, offset: Optional[int] = None
    ) -> PointsLeaderboard:
        """`GET /public/points/leaderboard`. The points season board, signed out.

        Handles are referral codes, never wallets; `is_me` is always false
        here. `limit` is clamped to 1 to 100 on the server.
        """
        return PointsLeaderboard.from_dict(
            self._request(
                "GET", "/public/points/leaderboard", params={"limit": limit, "offset": offset}
            )
        )

    def resolve_referral(self, code: str) -> PublicReferral:
        """`GET /public/referral/{code}`. Whether a referral code or handle exists.

        Raises `PonkNotFoundError` when it does not. Reveals no wallet and no
        figure. No key needed.
        """
        return PublicReferral.from_dict(
            self._request("GET", "/public/referral/{0}".format(_seg(code)))
        )

    def agents_activity(self) -> AgentsActivity:
        """`GET /public/agents-activity`. What the board's agents are doing now.

        The confirmed actions (open, rebalance, compound, claim, exit) of the
        last 24 hours and every live hold with the reason the agent is holding
        and how many times it has checked. Same agents and same privacy as the
        leaderboard; no event carries an agent id, a slug, a name or a wallet.
        No key needed.
        """
        return AgentsActivity.from_dict(self._request("GET", "/public/agents-activity"))

    def ponkillionaires_week(self) -> PonkillionairesWeek:
        """`GET /public/ponkillionaires/week`. This week's race and last week's winners.

        The top three by profit win a lower agent fee rate for the following
        week plus points (`prizes`). Owners appear under the identity they
        chose on the board. No key needed.
        """
        return PonkillionairesWeek.from_dict(
            self._request("GET", "/public/ponkillionaires/week")
        )

    # -- People, public ----------------------------------------------------

    def profile(self, key: str) -> Profile:
        """`GET /public/people/{key}`. A public profile.

        `key` is an @handle (with or without the @), any /r/ referral code, a
        shown wallet, or a `t-<owner_key>` tag. A private account answers with
        its handle, bio, X and picture only. Raises `PonkNotFoundError` for a
        key that names nothing public. No key needed.
        """
        return Profile.from_dict(
            self._request("GET", "/public/people/{0}".format(_seg(key.lstrip("@"))))
        )

    def followers(self, key: str, cursor: Optional[str] = None) -> PeopleList:
        """`GET /public/people/{key}/followers`. Who follows this person.

        Private followers are counted, never named. Page with `next_cursor`.
        """
        return PeopleList.from_dict(
            self._request(
                "GET", "/public/people/{0}/followers".format(_seg(key.lstrip("@"))), params={"cursor": cursor}
            )
        )

    def following(self, key: str, cursor: Optional[str] = None) -> PeopleList:
        """`GET /public/people/{key}/following`. Who this person follows."""
        return PeopleList.from_dict(
            self._request(
                "GET", "/public/people/{0}/following".format(_seg(key.lstrip("@"))), params={"cursor": cursor}
            )
        )

    def person_activity(
        self,
        key: str,
        *,
        cursor: Optional[str] = None,
        kinds: Optional[str] = None,
        pnl_only: bool = False,
    ) -> SocialFeed:
        """`GET /public/people/{key}/activity`. One person's agent, LP, call and
        (when they share them) swap activity, newest first.

        `kinds` is `all`, `agents`, `lp`, `swaps` or `calls`; `pnl_only` keeps
        closes and exits with a P&L.
        """
        return SocialFeed.from_dict(
            self._request(
                "GET",
                "/public/people/{0}/activity".format(_seg(key.lstrip("@"))),
                params={"cursor": cursor, "kinds": kinds, "pnl": "true" if pnl_only else None},
            )
        )

    def person_positions(self, key: str) -> PersonPositions:
        """`GET /public/people/{key}/positions`. A person's open positions on
        Meteora, Orca and Raydium, each with its Copy action."""
        return PersonPositions.from_dict(
            self._request("GET", "/public/people/{0}/positions".format(_seg(key.lstrip("@"))))
        )

    def people_search(self, q: str, cursor: Optional[str] = None) -> PeopleSearch:
        """`GET /public/people-search?q=&cursor=`. Ponk accounts by @handle
        (the @ is optional), creator handle, /r/ code or display name, from the
        first letter, case-insensitive.

        An exact handle ranks first, then names that start with `q`, then names
        that contain it, the most followed first. Twenty a page: pass
        `next_cursor` back as `cursor`. No key needed.
        """
        return PeopleSearch.from_dict(
            self._request("GET", "/public/people-search", params={"q": q, "cursor": cursor})
        )

    def recommended_people(self, limit: Optional[int] = None) -> Recommendations:
        """`GET /public/social/recommended?limit=`. Who to follow, with the
        reason for each, for a reader with no account. `limit` is 1 to 30
        (default 10). `my_recommended` is the same for your own account."""
        return Recommendations.from_dict(
            self._request("GET", "/public/social/recommended", params={"limit": limit})
        )

    def similar_people(self, key: str, limit: Optional[int] = None) -> Recommendations:
        """`GET /public/people/{key}/similar?limit=`. Traders like this one:
        the same pools in the last 30 days, and the people this person's
        followers also follow. Never the person themself."""
        return Recommendations.from_dict(
            self._request(
                "GET", "/public/people/{0}/similar".format(_seg(key.lstrip("@"))), params={"limit": limit}
            )
        )

    def people_board(
        self, window: Optional[str] = None, sort: Optional[str] = None, limit: Optional[int] = None
    ) -> PeopleBoard:
        """`GET /public/people-leaderboard`. Ponk accounts ranked over `window`
        (`24h`, `7d`, `30d`) by P&L, with ROI and vs HODL beside it."""
        return PeopleBoard.from_dict(
            self._request(
                "GET", "/public/people-leaderboard", params={"window": window, "sort": sort, "limit": limit}
            )
        )

    def live_feed(
        self, *, cursor: Optional[str] = None, kinds: Optional[str] = None, pnl_only: bool = False
    ) -> SocialFeed:
        """`GET /public/social/feed`. Activity of every public account, newest
        first (the signed-out Following tab)."""
        return SocialFeed.from_dict(
            self._request(
                "GET",
                "/public/social/feed",
                params={"cursor": cursor, "kinds": kinds, "pnl": "true" if pnl_only else None},
            )
        )

    # -- X Tracker, public -------------------------------------------------

    def stream_social(
        self, *, public: bool = True, timeout: Optional[float] = None
    ) -> Iterator[StreamEvent]:
        """Stream social activity over Server-Sent Events, indefinitely.

        ``GET /public/social/stream`` (``public=True``, no key) or
        ``GET /me/social/stream`` (``public=False``, your following graph,
        needs a key). Yields a :class:`~ponk.models.StreamEvent` per frame: one
        ``ready`` on connect, a ``row`` for each event as it happens, and a
        ``resync`` when the server wants the client to reload from
        :meth:`live_feed`. The 15s keep-alive comment is skipped.

        The API exposes no WebSocket: Server-Sent Events are the transport, and
        this is a one-way read. It is a long-lived generator, so iterating it
        blocks between events. ``timeout`` is the idle timeout in seconds
        (``None`` waits forever); exceeding it raises
        :class:`~ponk.errors.PonkTransportError`. Reconnection is the caller's:
        wrap the loop, and after a ``resync`` read :meth:`live_feed` to fill
        the gap before streaming again.
        """
        path = "/public/social/stream" if public else "/me/social/stream"
        url = self.base_url + path
        headers = {"Accept": "text/event-stream", "User-Agent": _USER_AGENT}
        if not public:
            credential = self.session_token or self.api_key
            if not credential:
                raise PonkError(
                    "stream_social(public=False) needs an API key or wallet "
                    "session: construct the client with api_key= or "
                    "session_token=. Nothing was sent."
                )
            headers["Authorization"] = "Bearer " + credential
        request = urllib.request.Request(url, headers=headers, method="GET")
        try:
            response = self._opener.open(request, timeout=timeout)
        except urllib.error.HTTPError as exc:
            raise error_from_response(exc.code, _decode(exc.read())) from None
        except urllib.error.URLError as exc:
            raise PonkTransportError("GET {0} failed: {1}".format(url, exc.reason)) from exc
        except socket.timeout as exc:
            raise PonkTransportError("GET {0} timed out".format(url)) from exc
        try:
            for name, payload in _iter_sse(response):
                try:
                    body = json.loads(payload) if payload else {}
                except ValueError:
                    body = {"raw": payload}
                yield StreamEvent(event=name, data=body)
        finally:
            response.close()

    def x_feed(
        self,
        *,
        before: Optional[str] = None,
        since: Optional[str] = None,
        limit: Optional[int] = None,
        category: Optional[str] = None,
        ca_only: bool = False,
        min_followers: Optional[int] = None,
        account: Optional[str] = None,
        q: Optional[str] = None,
        first_calls: bool = False,
        chains: Optional[Sequence[str]] = None,
    ) -> XFeed:
        """`GET /public/x/feed`. The curated X accounts' posts and events, newest first.

        `before` (RFC 3339) pages back: pass the previous page's
        `next_before`. `since` returns only what was seen after that time.
        `limit` is 1 to 100 (default 50). `category` is a comma-separated list
        of directory categories (`x_accounts().categories`). `ca_only` keeps
        posts that name a token. `account` is one handle, `q` a text search.
        `first_calls` keeps only posts that were the first call of a token.

        `chains` (a list of chain ids, or `"all"`; `None` is every chain)
        keeps a post that names a token on one of them; a post that names no
        token is always kept. Each token a post names carries its `chain`.
        """
        return XFeed.from_dict(
            self._request(
                "GET",
                "/public/x/feed",
                params={
                    "before": before,
                    "since": since,
                    "limit": limit,
                    "category": category,
                    "ca": "1" if ca_only else None,
                    "minFollowers": min_followers,
                    "account": account,
                    "q": q,
                    "first": "1" if first_calls else None,
                    "chains": _chains_param(chains),
                },
            )
        )

    def x_trending(
        self,
        window: Optional[str] = None,
        limit: Optional[int] = None,
        *,
        chains: Optional[Sequence[str]] = None,
    ) -> XTrending:
        """`GET /public/x/trending?window=&limit=&chains=`. Tokens trending on X.

        `window` is `1h` (default) or `24h`; `limit` is 1 to 50 (default 25).
        Each token carries its first caller and the multiple since that call.
        `chains` (a list of chain ids, or `"all"`) ranks over mentions on
        those chains only; `None` is every chain.
        """
        return XTrending.from_dict(
            self._request(
                "GET",
                "/public/x/trending",
                params={"window": window, "limit": limit, "chains": _chains_param(chains)},
            )
        )

    def x_callers(
        self, days: Optional[int] = None, *, chains: Optional[Sequence[str]] = None
    ) -> XCallers:
        """`GET /public/x/callers?days=&chains=`. The caller leaderboard, up to 50 accounts.

        `days` is 1 to 90 (default 30). Ranked by median 24h multiple, then by
        calls. Under `chains` a caller's record is their calls on those chains.
        """
        return XCallers.from_dict(
            self._request(
                "GET", "/public/x/callers", params={"days": days, "chains": _chains_param(chains)}
            )
        )

    def calls_feed(
        self,
        source: Optional[str] = None,
        mint: Optional[str] = None,
        wallet: Optional[str] = None,
        before: Optional[str] = None,
        limit: Optional[int] = None,
        *,
        chains: Optional[Sequence[str]] = None,
    ) -> CallsFeed:
        """`GET /public/calls`. The Ponk Calls feed, newest first. Public.

        `source` is `ponk` (default), `x` or `all`; `before` an RFC 3339
        cursor (the previous page's `next_before`). `mint` keeps one token: a
        Solana mint or an EVM token id (`ponk.evm.token_id`,
        `eip155:<chain id>:0x...`). `wallet` keeps one caller. `chains` (a
        list of chain ids, or `"all"`; `None` is every chain) keeps calls on
        tokens on those chains. Each call carries its `chain`.

        Returns `CallsFeed` (0.16.0; earlier versions returned the decoded
        body). `raw_json` keeps the whole body.
        """
        return CallsFeed.from_dict(
            self._request(
                "GET",
                "/public/calls",
                params={
                    "source": source,
                    "mint": mint,
                    "wallet": wallet,
                    "before": before,
                    "limit": limit,
                    "chains": _chains_param(chains),
                },
            )
        )

    def callers_board(
        self,
        days: Optional[int] = None,
        source: Optional[str] = None,
        *,
        chains: Optional[Sequence[str]] = None,
    ) -> CallersBoard:
        """`GET /public/calls/callers`. The callers board, ranked by median 24h
        multiple, then calls. Public. Under `chains` a caller's record is their
        calls on those chains. Returns `CallersBoard` (0.16.0; earlier
        versions returned the decoded body)."""
        return CallersBoard.from_dict(
            self._request(
                "GET",
                "/public/calls/callers",
                params={"days": days, "source": source, "chains": _chains_param(chains)},
            )
        )

    def caller(self, who: str) -> Any:
        """`GET /public/calls/caller/{who}`. One caller's profile and calls. Public."""
        return self._request("GET", "/public/calls/caller/" + _seg(who))

    def call(self, call_id: str) -> Any:
        """`GET /public/calls/{id}`. One call with its outcome so far. Public."""
        return self._request("GET", "/public/calls/" + _seg(call_id))

    def x_account(self, handle: str, days: Optional[int] = None) -> XAccountCard:
        """`GET /public/x/account/{handle}`. One X account's caller card: calls,
        multiples, hit rate, 2x rate, first calls, rank and recent calls over
        `days` (default 30)."""
        return XAccountCard.from_dict(
            self._request(
                "GET", "/public/x/account/{0}".format(_seg(handle.lstrip("@"))), params={"days": days}
            )
        )

    def top_calls(
        self,
        days: Optional[int] = None,
        limit: Optional[int] = None,
        source: Optional[str] = None,
        *,
        chains: Optional[Sequence[str]] = None,
    ) -> TopCalls:
        """`GET /public/calls/top`. The best calls of the last `days` (default 7,
        up to 90), ranked by their multiple since the call. `source` is `ponk`
        (default), `x` or `all`. `chains` (a list of chain ids, or `"all"`)
        keeps calls on tokens on those chains."""
        return TopCalls.from_dict(
            self._request(
                "GET",
                "/public/calls/top",
                params={
                    "days": days,
                    "limit": limit,
                    "source": source,
                    "chains": _chains_param(chains),
                },
            )
        )

    def x_token(self, mint: str) -> XToken:
        """`GET /public/x/token/{mint}`. Every tracked mention of one token.

        `mint` is a Solana mint or an EVM token id
        (`ponk.evm.token_id("bsc", "0x...")`); the colons of an EVM id are
        percent-encoded in the path. The answer carries the token's `chain`
        and, on an EVM token, `price_source`. Raises `PonkBadRequestError`
        for a string that is not a token id.
        """
        return XToken.from_dict(
            self._request("GET", "/public/x/token/{0}".format(_seg(mint)))
        )

    def x_accounts(self) -> XDirectory:
        """`GET /public/x/accounts`. The curated account directory and its categories."""
        return XDirectory.from_dict(self._request("GET", "/public/x/accounts"))

    def x_status(self) -> XSource:
        """`GET /public/x/status`. The feed source's state: `live`, `degraded`, `down` or `starting`."""
        return XSource.from_dict(self._request("GET", "/public/x/status"))

    # -- Wallet Tracker, public --------------------------------------------

    def wallets_feed(
        self,
        *,
        before: Optional[str] = None,
        limit: Optional[int] = None,
        kind: Optional[str] = None,
        min_usd: Optional[float] = None,
        token: Optional[str] = None,
        wallet: Optional[str] = None,
        chains: Optional[Sequence[str]] = None,
    ) -> WalletFeed:
        """`GET /public/wallets/feed`. The curated wallets' swaps and LP actions, merged.

        `before` is the previous page's `next_before`. `kind` is a
        comma-separated filter: `buy`, `sell`, `swap`, `lp` (every liquidity
        kind) or any single kind. `min_usd` drops smaller rows, `token` keeps
        rows touching one token (a Solana mint or an EVM token id), `wallet`
        keeps one wallet (a Solana address or an EVM `0x` address). `chains`
        (a list of chain ids, or `"all"`; `None` is every chain) keeps events
        on those chains. Each event carries its `chain` and `explorer_url`.
        """
        return WalletFeed.from_dict(
            self._request(
                "GET",
                "/public/wallets/feed",
                params={
                    "before": before,
                    "limit": limit,
                    "kind": kind,
                    "minUsd": min_usd,
                    "token": token,
                    "wallet": wallet,
                    "chains": _chains_param(chains),
                },
            )
        )

    def wallet_pnl(self, address: str) -> WalletPnl:
        """`GET /public/wallets/{address}/pnl`. Trading P&L per token for any
        Solana wallet, from its swaps. No key needed. An EVM address answers
        422 (`PonkUnprocessableError`): its moves are on `wallet_activity`."""
        return WalletPnl.from_dict(
            self._request("GET", "/public/wallets/{0}/pnl".format(_seg(address)))
        )

    def tracked_lps(self) -> TrackedLps:
        """`GET /public/wallets/positions`. Open LP positions of the curated
        wallets on Meteora, Orca and Raydium."""
        return TrackedLps.from_dict(self._request("GET", "/public/wallets/positions"))

    def wallets_defaults(self) -> CuratedWallets:
        """`GET /public/wallets/defaults`. The curated wallet list and where each comes from."""
        return CuratedWallets.from_dict(self._request("GET", "/public/wallets/defaults"))

    def wallets_status(self) -> WalletSource:
        """`GET /public/wallets/status`. The chain reader's state: `live`, `slowed` or `starting`."""
        return WalletSource.from_dict(self._request("GET", "/public/wallets/status"))

    def wallet_activity(
        self,
        address: str,
        *,
        before: Optional[str] = None,
        limit: Optional[int] = None,
        kind: Optional[str] = None,
        min_usd: Optional[float] = None,
        token: Optional[str] = None,
        chains: Optional[Sequence[str]] = None,
    ) -> WalletActivity:
        """`GET /public/wallets/{address}/activity`. Any wallet's recent swaps and LP actions.

        `address` is a Solana address or an EVM `0x` address (one wallet on
        all five EVM chains). A wallet the tracker already stores is served
        from there (`mode == "tracked"`, pageable with `before`). Any other
        Solana wallet is read from chain for this request (`mode == "live"`,
        one page). An EVM wallet is read once it is tracked: untracked it
        answers `mode == "untracked"` with no items. Rate limited per IP.
        Filters, `chains` included, as in `wallets_feed`.
        """
        return WalletActivity.from_dict(
            self._request(
                "GET",
                "/public/wallets/{0}/activity".format(_seg(address)),
                params={
                    "before": before,
                    "limit": limit,
                    "kind": kind,
                    "minUsd": min_usd,
                    "token": token,
                    "chains": _chains_param(chains),
                },
            )
        )

    # -- identity ----------------------------------------------------------

    def whoami(self) -> WhoAmI:
        """`GET /v1/me`. The first call any integration should make."""
        return WhoAmI.from_dict(self._request("GET", "/v1/me"))

    # -- agents, read ------------------------------------------------------

    def list_agents(self) -> List[Agent]:
        """`GET /v1/agents`. Every agent this key's wallet owns."""
        return Agent.from_list(self._request("GET", "/v1/agents"))

    def get_agent(self, agent_id: str) -> Agent:
        """`GET /v1/agents/{id}`. A foreign or missing id is 404 alike."""
        return Agent.from_dict(self._request("GET", "/v1/agents/{0}".format(_seg(agent_id))))

    def agent_performance(self, agent_id: str) -> AgentPerformance:
        """`GET /v1/agents/{id}/performance`. Live value, PnL, fees, IL."""
        return AgentPerformance.from_dict(
            self._request("GET", "/v1/agents/{0}/performance".format(_seg(agent_id)))
        )

    def agent_position(self, agent_id: str) -> AgentPosition:
        """`GET /v1/agents/{id}/position`. The live on-chain range."""
        return AgentPosition.from_dict(
            self._request("GET", "/v1/agents/{0}/position".format(_seg(agent_id)))
        )

    def agent_wallet(self, agent_id: str) -> AgentWallet:
        """`GET /v1/agents/{id}/wallet`. The agent's own managed wallet.

        Autonomous agents only. For an agent on an EVM chain the answer is
        the EVM view (`AgentWallet.is_evm`): the deposit address, the gas
        coin and its balances in wei and USD, the one withdrawal address and
        `mandate_status`. Raises `PonkNotFoundError` until the wallet exists;
        `create_agent_wallet` creates it.
        """
        return AgentWallet.from_dict(
            self._request("GET", "/v1/agents/{0}/wallet".format(_seg(agent_id)))
        )

    def agent_mandate(self, agent_id: str) -> Mandate:
        """`GET /v1/agents/{id}/mandate`. The custody mandate the agent signs under.

        What ponk may do for this agent, the caps, and when that authority
        runs out. Lapsing is a pure clock fact that nothing on chain records,
        so poll this rather than waiting for a failure:

            m = ponk.agent_mandate(agent_id)
            if m.seconds_remaining is not None and m.seconds_remaining < 3 * 86400:
                warn("renew the mandate in the app", m.expires_at)

        Raises `PonkNotFoundError` when the agent has no managed wallet or no
        active mandate, which means "not autonomous". Any key scope may read
        it.
        """
        return Mandate.from_dict(
            self._request("GET", "/v1/agents/{0}/mandate".format(_seg(agent_id)))
        )

    def mandates(self) -> Mandates:
        """`GET /v1/agents/mandates`. Every autonomous agent's mandate, the
        ones that need renewing first.

        Each row's `state` is `active`, `expiring` (inside
        `expiring_within_days`), `expired` or `none` (never signed), with its
        own `renew_url`. `renew_all_url` is the one page where your wallet signs
        every renewal in turn, `None` when nothing needs it. Reads only: a
        mandate is never extended without your wallet's signature.
        """
        return Mandates.from_dict(self._request("GET", "/v1/agents/mandates"))

    def list_positions(self) -> List[Position]:
        """`GET /v1/positions`. Every LP position the wallet holds.

        Agent-managed or not, re-read from chain on each call.
        """
        return Position.from_list(self._request("GET", "/v1/positions"))

    def list_logs(self, limit: Optional[int] = None) -> List[ActionLog]:
        """`GET /v1/logs`. Recent agent activity, newest first.

        `limit` defaults to 100 on the server and is clamped to 1 to 500.
        """
        return ActionLog.from_list(
            self._request("GET", "/v1/logs", params={"limit": limit})
        )

    def agent_value_history(self, agent_id: str, range: Optional[str] = None) -> ValueHistory:
        """`GET /v1/agents/{id}/value-history?range=`. Value against holding.

        The position's value per bucket next to what its opening tokens would
        be worth held. `range` is `24h`, `7d` (server default), `30d` or `all`.
        A bucket with no reading is `None`, never filled in.
        """
        return ValueHistory.from_dict(
            self._request(
                "GET",
                "/v1/agents/{0}/value-history".format(_seg(agent_id)),
                params={"range": range},
            )
        )

    def agent_decisions(
        self, agent_id: str, hours: Optional[int] = None, limit: Optional[int] = None
    ) -> Dict[str, Any]:
        """`GET /v1/agents/{id}/decisions?hours&limit`. Why the agent acted or held.

        The server-computed agent state, what it evaluated, what it declined
        and why, and which economics basis ran. Returned as the decoded JSON
        object. `hours` defaults to 24 (1 to 720), `limit` to 50.

        `next_check_at` is when the agent's loop scheduled its next check,
        `None` when the loop is not running (stopped, paused, between
        restarts); show no countdown then rather than a guessed one.
        """
        return self._request(
            "GET",
            "/v1/agents/{0}/decisions".format(_seg(agent_id)),
            params={"hours": hours, "limit": limit},
        )

    def get_public_link(self, agent_id: str) -> PublicLink:
        """`GET /v1/agents/{id}/public-link`. The agent's live leaderboard link.

        Raises `PonkNotFoundError` when the agent is not shared.
        """
        return PublicLink.from_dict(
            self._request("GET", "/v1/agents/{0}/public-link".format(_seg(agent_id)))
        )

    def list_follows(self) -> Follows:
        """`GET /v1/follows`. Slugs of the shared agents this account follows."""
        return Follows.from_dict(self._request("GET", "/v1/follows"))

    def points(self) -> MyPoints:
        """`GET /v1/points`. This account's standing in the active points season."""
        return MyPoints.from_dict(self._request("GET", "/v1/points"))

    def points_leaderboard(
        self, limit: Optional[int] = None, offset: Optional[int] = None
    ) -> PointsLeaderboard:
        """`GET /v1/points/leaderboard`. The season board with your row marked `is_me`."""
        return PointsLeaderboard.from_dict(
            self._request("GET", "/v1/points/leaderboard", params={"limit": limit, "offset": offset})
        )

    def referral(self) -> Referral:
        """`GET /v1/referral`. Codes, handle, referred count, referral money and tier.

        Earned, owed and unproven are separate facts; never add them.
        `share_bps` is your share of ponk's platform fee on the people you
        referred, paid in the fee transaction itself.
        """
        return Referral.from_dict(self._request("GET", "/v1/referral"))

    def creator_dashboard(self, days: Optional[int] = None) -> CreatorDashboard:
        """`GET /v1/referral/creator?days=`. The Creator dashboard by UTC day.

        `days` defaults to 30 (clamped 7 to 90). Raises `PonkNotFoundError`
        for an account without the Creator tier; claiming a handle grants it.
        """
        return CreatorDashboard.from_dict(
            self._request("GET", "/v1/referral/creator", params={"days": days})
        )

    def check_handle(self, handle: str) -> HandleCheck:
        """`GET /v1/referral/handle/check?handle=`. Can this account claim /r/<handle>."""
        return HandleCheck.from_dict(
            self._request("GET", "/v1/referral/handle/check", params={"handle": handle})
        )

    def get_json(self, path: str, params: Optional[Mapping[str, Any]] = None) -> Any:
        """Any GET this client does not name, decoded as raw JSON.

        The escape hatch for a field or a route added to the API after this
        version, so an integration is never blocked waiting for a release. The
        Rust client has carried the same method; this is the Python half of
        that parity.

        `path` starts with a slash and is appended to the base URL. It is sent
        verbatim, so build it yourself and quote anything that came from
        outside your own code.
        """
        return self._request("GET", path, params=params)

    # -- agents, write (needs a `trade` key) -------------------------------

    def create_agent(
        self,
        *,
        name: str,
        wallet_address: str,
        dex: str,
        strategy: str,
        config: Mapping[str, Any],
        pool_address: Optional[str] = None,
        position_address: Optional[str] = None,
        dry_run: bool,
        accept_pool_risk: bool = False,
        chain: Optional[str] = None,
        withdrawal_address: Optional[str] = None,
    ) -> Agent:
        """`POST /v1/agents`. Create an agent.

        This creates an agent on any chain. `chain` and `withdrawal_address`
        are for an agent on an EVM chain, where `create_evm_agent` builds the
        config for you; leave both out for a Solana agent.

        `wallet_address` must be this key's own wallet; anything else is
        rejected as a cross-account attempt. `config` is validated against
        `strategy`, so a mismatched shape comes back as a field-precise 400
        rather than a broken agent.

        An agent created here is stamped `origin='api'` and pays the API
        performance rate for its whole life, including after you enable
        autonomous mode for it in the app. `ponk_perks(wallet).api_agent_fee`
        is that rate.

        `dry_run` is REQUIRED here, although the server would accept it
        omitted, because the `/v1` default is the opposite of the app's: an
        omitted `dry_run` on `POST /v1/agents` creates a LIVE agent
        (`dry_run=false`). Pass `dry_run=True` for an agent that runs its whole
        strategy loop and logs every decision to `list_logs` without sending a
        transaction, or `dry_run=False` for a live one. Anything that is not a
        `bool` raises `TypeError` before a request is sent; the server refuses
        non-booleans too.

        A live agent created here is still non-custodial (`wallet_source`
        `external`, `mode` `manual`) until a mandate signed in the app makes it
        autonomous, so it can recommend but cannot sign for funds.

        `dex` is `meteora_dlmm`, `meteora_damm_v2`, `orca`, `ponk_clouds` or
        `raydium`. A Meteora DAMM v2 position is a share of the pool with no
        range, so only `monitor_only` and `fee_collector` run there; a range
        strategy on it is refused. Autonomy is offered there: a
        `fee_collector` created with no `position_address` opens its own
        share of the pool from its agent wallet once it is funded and
        autonomous, then compounds or claims and exits on its take-profit or
        stop-loss. An agent that is not autonomous never opens one there, so
        give it the `position_address` of a position you hold.

        For `strategy="entry_agent"` (Degen Mode) the agent starts with no
        pool: `pool_address` and `position_address` are ignored, and the
        config's `venues` must include one where ponk can discover pools,
        which today is only `meteora_dlmm`.
        Its config may carry a bin step filter, `min_bin_step` and
        `max_bin_step` (each 1 to 1000, max at least min), so the screener only
        enters pools inside that band.

        The deploy gate refuses a pool that is young (under 30 days), thin
        (under $50K liquidity), quiet (under $10K 24h volume) or unsettled (a
        100% move) with a 422 that names the reason. Those checks are advice:
        `accept_pool_risk=True` creates the agent on that pool anyway, after
        you have read the reason. Anything that would make the transaction
        itself fail still refuses.
        """
        if not isinstance(dry_run, bool):
            raise TypeError(
                "dry_run must be True or False, got {0!r}. On /v1 an omitted "
                "dry_run means a LIVE agent, so this client makes you say "
                "which one you want.".format(dry_run)
            )
        body: Dict[str, Any] = {
            "name": name,
            "wallet_address": wallet_address,
            "dex": dex,
            "strategy": strategy,
            "config": config,
            "dry_run": dry_run,
        }
        if pool_address is not None:
            body["pool_address"] = pool_address
        if position_address is not None:
            body["position_address"] = position_address
        if accept_pool_risk:
            body["accept_pool_risk"] = True
        if chain is not None:
            body["chain"] = chain
        if withdrawal_address is not None:
            body["withdrawal_address"] = withdrawal_address
        return Agent.from_dict(self._request("POST", "/v1/agents", body=body))

    def pause_agent(self, agent_id: str) -> Agent:
        """`POST /v1/agents/{id}/pause`. Stop the loop.

        The position stays open and keeps earning. Nothing is closed or swept.
        On a Perpetuals agent the same call pauses it: it opens nothing new,
        and its resting stop and Liquidation Guard keep running.
        """
        return Agent.from_dict(
            self._request("POST", "/v1/agents/{0}/pause".format(_seg(agent_id)))
        )

    def resume_agent(self, agent_id: str) -> Agent:
        """`POST /v1/agents/{id}/resume`. Restart the loop."""
        return Agent.from_dict(
            self._request("POST", "/v1/agents/{0}/resume".format(_seg(agent_id)))
        )

    def set_dry_run(self, agent_id: str, dry_run: bool) -> Agent:
        """`POST /v1/agents/{id}/dry-run`. Simulate instead of sending."""
        return Agent.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/dry-run".format(_seg(agent_id)),
                body={"dry_run": dry_run},
            )
        )

    def set_autonomous(self, agent_id: str, enabled: bool) -> AutonomousState:
        """`POST /v1/agents/{id}/autonomous`. Start or stop autonomous signing.

        `True` turns autonomous signing on USING the custody mandate the owner
        already signed in the app. It creates no mandate and cannot: the
        server requires the agent's own managed wallet with an active,
        unexpired mandate whose withdrawal address is still this account's
        wallet, and refuses with `PonkUnprocessableError` (and a sentence
        saying which) otherwise. Enabling also sets the agent live
        (`dry_run=false`) and sends the owner a notification naming "a ponk
        API key" as the credential that did it.

        `False` turns it off and is always allowed. It touches no funds: any
        position and balance stay in the managed wallet and stay withdrawable.
        It does NOT revoke the mandate, so `True` can re-arm the agent later
        while the mandate is unexpired.

        Only `{"enabled": ...}` is sent, never a `grant`; the server answers
        422 to a body carrying one. Read `status` on the result: enabling does
        not restart a `stopped` agent, which still needs `resume_agent`.
        """
        if not isinstance(enabled, bool):
            raise TypeError("enabled must be True or False, got {0!r}".format(enabled))
        return AutonomousState.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/autonomous".format(_seg(agent_id)),
                body={"enabled": enabled},
            )
        )

    def set_mode(self, agent_id: str, mode: str) -> Agent:
        """`POST /v1/agents/{id}/mode`. `manual` or `auto`."""
        return Agent.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/mode".format(_seg(agent_id)),
                body={"mode": mode},
            )
        )

    def update_config(self, agent_id: str, patch: Mapping[str, Any]) -> Agent:
        """`PATCH /v1/agents/{id}/config`. Change how an agent recenters.

        `patch` is a flat partial patch: a key with a value sets it, a key set
        to `None` clears it back to its default, an absent key is unchanged.
        On a bin rebalancer, conservative or volatility-aware agent the keys
        are `recenter_mode` (`recenter`, `ping_pong` or `extend`),
        `rebalance_direction`, `liquidity_shape`, `ping_pong_bid_bins`,
        `ping_pong_ask_bins`, `ping_pong_spread_bins`, `shape_below`,
        `shape_above`, `ratio_below_pct`, `rebalance_buffer`,
        `schedule_secs`, `cooldown_sec` (60 to 86400) and
        `max_rebalances_per_day` (1 to 96). `recenter_mode="keep_side"` with
        `keep_side` (`token_x` or `token_y`) keeps the position one-sided on
        that token. On Meteora, `reshape` (`{"shape", "trigger_bins",
        "buffer_bins"?, "alternate"?}`, trigger 1 to 51) re-deposits into the
        same position at N bins out instead of closing and reopening; `None`
        turns it off. Adaptive range recovery takes `rebalance_cooldown_sec`
        and `max_rebalances_per_day`. Any other key, the range width included, raises
        `PonkUnprocessableError` naming it. Moves no funds; applies to the
        next recenter.

        On an EVM agent, `{"evm": {"stake": True}}` (`ponk.evm.stake_config`)
        stakes the position for CAKE or AERO from the next open or recenter,
        on `pancakeswap_v3`, `aerodrome_slipstream` and `aerodrome_classic`;
        it is refused elsewhere. `set_stake_rewards` sends exactly that.
        """
        return Agent.from_dict(
            self._request(
                "PATCH",
                "/v1/agents/{0}/config".format(_seg(agent_id)),
                body=dict(patch),
            )
        )

    def update_exits(
        self,
        agent_id: str,
        tp_sl: Optional[Mapping[str, Any]] = None,
        automation: Optional[Mapping[str, Any]] = None,
    ) -> Agent:
        """`POST /v1/agents/{id}/exits`. Change exits and fee handling.

        `tp_sl` and `automation` are partial patches with the same rule as
        `update_config` (`None` inside a block clears that key). A block left
        unset is not sent and stays as stored. Moves no funds.

        Besides `stop_loss_pct` and `take_profit_pct`, `tp_sl` takes
        `take_profit_market_cap_usd` (the volatile token's market cap),
        `take_profit_position_value_usd` (the position's two legs) and
        `take_profit_value_with_fees_usd` (legs plus unclaimed fees), each a
        positive USD figure, and `take_profit_ladder`: up to 5 rungs, each
        `{"trigger_pnl_pct": 0.10, "fraction": 0.25}` (realize a quarter of
        the original position at +10%), on Solana and EVM agents alike.
        """
        body: Dict[str, Any] = {}
        if tp_sl is not None:
            body["tp_sl"] = dict(tp_sl)
        if automation is not None:
            body["automation"] = dict(automation)
        return Agent.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/exits".format(_seg(agent_id)),
                body=body,
            )
        )

    def set_auto_compound(
        self,
        agent_id: str,
        auto_compound: bool,
        min_claimable_base_units: Optional[int] = None,
        min_claimable_usd: Optional[float] = None,
    ) -> Agent:
        """`POST /v1/agents/{id}/auto-compound`. Turn auto-compound on or off.

        Unset floors are not sent: the base-units floor then defaults to 0
        (the gas dust gate) and the dollar floor stays off. Turning it on while
        the agent accumulates fees raises `PonkUnprocessableError`. Moves no
        funds.
        """
        body: Dict[str, Any] = {"auto_compound": auto_compound}
        if min_claimable_base_units is not None:
            body["compound_min_claimable_base_units"] = min_claimable_base_units
        if min_claimable_usd is not None:
            body["compound_min_claimable_usd"] = min_claimable_usd
        return Agent.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/auto-compound".format(_seg(agent_id)),
                body=body,
            )
        )

    def optimize_draft(self, draft: Mapping[str, Any]) -> Dict[str, Any]:
        """`POST /v1/agents/optimize-draft`. Rank settings for a draft agent.

        The same answer the app's builder shows, for a draft `create_agent`
        body. Returned as the decoded JSON object. Needs a `trade` key (the
        scope `create_agent` needs). Moves no funds and creates nothing.
        """
        return self._request("POST", "/v1/agents/optimize-draft", body=dict(draft))

    def copy_agent(
        self,
        source: Any,
        *,
        name: str,
        wallet_address: str,
        dry_run: bool,
        config_overrides: Optional[Mapping[str, Any]] = None,
    ) -> Agent:
        """Copy a shared agent: `create_agent` from its public `copy` block.

        `source` is a slug, a `PublicAgent` or a `LeaderboardRow`. A slug is
        read with `public_agent` first. The new agent is yours, on your
        wallet, with the same venue, pool, strategy and config; nothing of the
        owner's is shared. `config_overrides` is merged over the copied config
        (for example a narrower range). `dry_run` is required, as in
        `create_agent`.
        """
        if isinstance(source, str):
            source = self.public_agent(source)
        copy = getattr(source, "copy", None)
        if copy is None or not copy.strategy or not copy.dex:
            raise ValueError("that agent carries no copy block to start from")
        config: Dict[str, Any] = dict(copy.config or {})
        if config_overrides:
            config.update(config_overrides)
        return self.create_agent(
            name=name,
            wallet_address=wallet_address,
            dex=copy.dex,
            pool_address=copy.pool_address,
            strategy=copy.strategy,
            config=config,
            dry_run=dry_run,
        )

    def share_agent(
        self,
        agent_id: str,
        *,
        hide_usd: bool = False,
        show_onchain: Optional[bool] = None,
    ) -> PublicLink:
        """`POST /v1/agents/{id}/public-link`. Publish an agent to the leaderboard.

        Idempotent: one live link per agent, and calling again changes its
        privacy switches. `hide_usd=True` shares percentages only.
        `show_onchain` publishes the agent wallet, position and signatures;
        left as `None` it keeps what the link has (a new link starts without
        it), and it is always off while `hide_usd` is set. Ponk Clouds agents
        cannot be shared while Clouds is parked (`PonkUnprocessableError`).
        """
        body: Dict[str, Any] = {"hide_usd": hide_usd}
        if show_onchain is not None:
            body["show_onchain"] = show_onchain
        return PublicLink.from_dict(
            self._request("POST", "/v1/agents/{0}/public-link".format(_seg(agent_id)), body=body)
        )

    def unshare_agent(self, agent_id: str) -> LinkRevoked:
        """`DELETE /v1/agents/{id}/public-link`. Stop sharing. The slug stays dead."""
        return LinkRevoked.from_dict(
            self._request("DELETE", "/v1/agents/{0}/public-link".format(_seg(agent_id)))
        )

    def follow(self, slug: str) -> Follow:
        """`POST /v1/follows/{slug}`. Be told when a shared agent opens, rebalances or exits.

        Idempotent. Following your own agent raises `PonkUnprocessableError`.
        """
        return Follow.from_dict(self._request("POST", "/v1/follows/{0}".format(_seg(slug))))

    def unfollow(self, slug: str) -> Follow:
        """`DELETE /v1/follows/{slug}`. Stop following. Idempotent."""
        return Follow.from_dict(self._request("DELETE", "/v1/follows/{0}".format(_seg(slug))))

    def follow_person(self, key: str) -> FollowState:
        """`POST /v1/people/{key}/follow`. Follow a person: their agent, LP,
        call and shared swap activity lands in your Following feed, and you are
        told in the bell and on Telegram when linked. Idempotent. Needs a
        `trade` key."""
        return FollowState.from_dict(
            self._request("POST", "/v1/people/{0}/follow".format(_seg(key.lstrip("@"))))
        )

    def unfollow_person(self, key: str) -> FollowState:
        """`DELETE /v1/people/{key}/follow`. Stop following. Idempotent. Needs a
        `trade` key."""
        return FollowState.from_dict(
            self._request("DELETE", "/v1/people/{0}/follow".format(_seg(key.lstrip("@"))))
        )

    def my_recommended(self, limit: Optional[int] = None) -> Recommendations:
        """`GET /v1/social/recommended?limit=`. Who to follow, for your
        account: also ranked by who the people you follow follow, leaving out
        who you already follow or dismissed."""
        return Recommendations.from_dict(
            self._request("GET", "/v1/social/recommended", params={"limit": limit})
        )

    def dismiss_recommended(self, key: str) -> Dict[str, Any]:
        """`POST /v1/social/recommended/{key}/dismiss`. Never suggest this
        person again. Answers `{"key", "dismissed": true}`. Needs a `trade`
        key."""
        return self._request(
            "POST", "/v1/social/recommended/{0}/dismiss".format(_seg(key.lstrip("@")))
        )

    def my_following(self) -> MyFollowing:
        """`GET /v1/me/following`. Everyone you follow, private accounts
        included, plus the shared agents you follow one by one."""
        return MyFollowing.from_dict(self._request("GET", "/v1/me/following"))

    def following_feed(
        self, *, cursor: Optional[str] = None, kinds: Optional[str] = None, pnl_only: bool = False
    ) -> SocialFeed:
        """`GET /v1/social/feed`. Your Following feed, newest first. `kinds` is
        `all`, `agents`, `lp`, `swaps` or `calls`; `pnl_only` keeps closes and
        exits with a P&L. Page with `next_cursor`."""
        return SocialFeed.from_dict(
            self._request(
                "GET",
                "/v1/social/feed",
                params={"cursor": cursor, "kinds": kinds, "pnl": "true" if pnl_only else None},
            )
        )

    def claim_handle(self, handle: str) -> Referral:
        """`POST /v1/referral/handle`. Claim or change this account's /r/<handle>.

        The old handle keeps working as a referral code, and a handle makes
        the account a Creator. Raises `PonkConflictError` when someone else
        owns it and `PonkBadRequestError` for a handle the rules refuse.
        """
        return Referral.from_dict(
            self._request("POST", "/v1/referral/handle", body={"handle": handle})
        )

    # -- agents, fund moving (needs a `trade` key) -------------------------

    def compound(self, agent_id: str) -> ActionReceipt:
        """`POST /v1/agents/{id}/compound`. Claim fees and redeposit them now.

        Autonomous agents on Meteora DLMM, Meteora DAMM v2, Orca and Raydium
        CLMM; a Ponk Clouds agent is refused (that venue has no fee claim).
        The position is read from chain, so the re-deposit cannot be
        redirected: on DAMM v2 it goes back into the same pool share. Takes
        the fund timeout.

        RETURNING IS NOT SUCCEEDING. A refusal at signing time, most commonly
        an expired custody mandate but also a risk halt or a daily-cap
        exhaustion, is recorded on the action rather than raised: the call
        answers HTTP 200 and this method returns a receipt whose `status` is
        failed, whose `signature` is `None`, and whose `error_message` says
        why. So check the receipt, not the absence of an exception:

            r = ponk.compound(agent_id)
            if r.signature is None:
                # nothing reached the chain; r.error_message says why, and
                # r.risk_failed_checks is populated when the risk engine was
                # the one that refused.
                ...
        """
        return ActionReceipt.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/compound".format(_seg(agent_id)),
                timeout=self.fund_timeout,
            )
        )

    def withdraw(self, agent_id: str, lamports: Optional[int] = None) -> Withdrawal:
        """`POST /v1/agents/{id}/withdraw`. Move SOL out of the agent's wallet.

        Omit `lamports` to sweep everything spendable. The destination is the
        wallet that owns the agent and cannot be named by the request.

        ON AN EVM AGENT this sweeps the idle tokens and the gas coin to the
        mandate's proven withdrawal address on the same chain, and only with
        no position open: with one open it raises `PonkUnprocessableError`
        with a sentence that says to exit. It stops the agent first
        (`resume_agent` starts it again). `lamports` is ignored there. Read
        `Withdrawal.status`, `sentence`, `amount_wei` and `received`.
        """
        body: Dict[str, Any] = {}
        if lamports is not None:
            body["lamports"] = lamports
        return Withdrawal.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/withdraw".format(_seg(agent_id)),
                body=body,
                timeout=self.fund_timeout,
            )
        )

    def exit_agent(self, agent_id: str, *, to_sol: Optional[bool] = None) -> Withdrawal:
        """`POST /v1/agents/{id}/exit`. The full stop.

        Halts the agent, closes its position and sweeps every token plus native
        SOL back to the owner's wallet. Idempotent: if a call times out the
        work keeps running on the server, and calling again continues it rather
        than double-sending.

        `to_sol=True` swaps the closed position's leftover tokens to SOL before
        the sweep (a ponk fee on the swapped amount); `to_sol=False` sends
        them as they are, no swap, no fee. Omitted, the agent's own
        `exit_to_sol` setting decides, and it defaults to True. A token that
        cannot be swapped is sent as it is; `Withdrawal.exit_notes` says why.

        ON AN EVM AGENT the exit stops the agent, unstakes and removes the
        whole position, unwraps, and sweeps every token and the gas coin to
        the mandate's proven withdrawal address on the same chain; `to_sol`
        is ignored. The answer carries the real amounts this call sent
        (`amount_wei`, `received`, `tx_hashes`) and `status`. An exit that
        does not finish in the call raises `PonkUnprocessableError` with the
        sentence, or answers `status` `incomplete`, and the agent keeps
        running the exit by itself until everything has left its wallet;
        calling again is safe and never pays twice. It works under an expired
        mandate too.
        """
        return Withdrawal.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/exit".format(_seg(agent_id)),
                body=_to_sol_body(to_sol),
                timeout=self.fund_timeout,
            )
        )

    def get_exit_to_sol(self, agent_id: str) -> ExitToSol:
        """`GET /v1/agents/{id}/exit-to-sol`. Whether this agent's exits swap
        leftover tokens to SOL (default True)."""
        return ExitToSol.from_dict(
            self._request("GET", "/v1/agents/{0}/exit-to-sol".format(_seg(agent_id)))
        )

    def set_exit_to_sol(self, agent_id: str, exit_to_sol: bool) -> ExitToSol:
        """`POST /v1/agents/{id}/exit-to-sol`. Turn the exit-to-SOL swap on or off.

        Automatic exits (take-profit, stop-loss, price stop, drawdown kill,
        bleed exit, custom kill rule, Degen Mode) honour it and leave the SOL
        in the agent wallet; a manual exit that does not pass `to_sol` uses it.
        Moves no funds. Needs a `trade` key.
        """
        if not isinstance(exit_to_sol, bool):
            raise TypeError("exit_to_sol must be a bool")
        return ExitToSol.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/exit-to-sol".format(_seg(agent_id)),
                body={"exit_to_sol": exit_to_sol},
            )
        )

    # -- the agent fleet (0.6.0) ---------------------------------------------

    def create_agents(
        self,
        agents: Sequence[Mapping[str, Any]],
        *,
        create_wallets: bool = True,
    ) -> FleetBatch:
        """`POST /v1/agents/batch`. Create many agents in one call.

        Each element is a `create_agent` body (`name`, `dex`, `strategy`,
        `config`, `pool_address`, `dry_run`, and `accept_pool_risk` to deploy
        past the pool checks). `wallet_address` may be left
        out: the server fills in the key's own wallet, the only value a create
        accepts. Each agent is created on its own through the same handler as
        `create_agent`, so one bad pool refuses only that item.

        `dry_run` is REQUIRED on every element, as in `create_agent`, because
        an omitted `dry_run` on `/v1` creates a LIVE agent. An element without
        a boolean `dry_run` raises `TypeError` before anything is sent.

        `create_wallets=True` (the default) also makes each new agent's own
        managed wallet, so the fleet is ready for `fund_prepare` in one step.
        A wallet that could not be made is reported on its item
        (`result["wallet_error"]`) and never undoes the create.

        Read the returned `FleetBatch` per item. `item.agent()` is the created
        agent; a `running` item is still going and `get_batch` collects it.
        Needs a `trade` key. Takes the fund timeout.
        """
        bodies: List[Dict[str, Any]] = []
        for i, a in enumerate(agents):
            body = dict(a)
            if not isinstance(body.get("dry_run"), bool):
                raise TypeError(
                    "agents[{0}] needs dry_run=True or False, got {1!r}. On /v1 an "
                    "omitted dry_run means a LIVE agent, so this client makes you "
                    "say which one you want.".format(i, body.get("dry_run"))
                )
            bodies.append(body)
        if not bodies:
            raise ValueError("agents must list at least one agent")
        return FleetBatch.from_dict(
            self._request(
                "POST",
                "/v1/agents/batch",
                body={"agents": bodies, "create_wallets": create_wallets},
                timeout=self.fund_timeout,
            )
        )

    def fund_prepare(self, transfers: Sequence[Any]) -> FundPlan:
        """`POST /v1/agents/fund/prepare`. Build the transfers that fund many agents.

        Each element is an agent id (top its wallet up to the venue's
        recommended opening balance), or a mapping
        `{"agent_id": ..., "lamports": ...}` for an exact amount. List each
        agent once.

        The server resolves every destination itself, under the owner scope:
        a request names agent ids, never addresses. It returns UNSIGNED
        SystemProgram transfers from the key's own wallet, packed into as few
        transactions as fit (ten agents fit in one, so one signature), each
        simulated against mainnet first.

        THIS CLIENT NEVER SIGNS, and neither does the server: it holds no key
        for your wallet. Open each of `plan.sign_urls` on ponk.exchange with
        your wallet connected and sign there, or sign
        `plan.transactions[i].unsigned_tx_b64` in wallet software you already
        control. `plan.needs_mandate` lists the agents that still need a
        custody mandate signed in the app before they can act on the funds.

        A plan the server refuses (balance short, a failed simulation) comes
        back with `ok` false and `refusal` set, not as an exception. Needs a
        `trade` key.
        """
        items: List[Dict[str, Any]] = []
        for t in transfers:
            if isinstance(t, str):
                items.append({"agent_id": t})
            elif isinstance(t, Mapping):
                item: Dict[str, Any] = {"agent_id": t["agent_id"]}
                if t.get("lamports") is not None:
                    item["lamports"] = int(t["lamports"])
                items.append(item)
            else:
                raise TypeError(
                    "each transfer is an agent id or {'agent_id': ..., 'lamports': ...}, "
                    "got {0!r}".format(t)
                )
        if not items:
            raise ValueError("transfers must list at least one agent")
        return FundPlan.from_dict(
            self._request("POST", "/v1/agents/fund/prepare", body={"transfers": items})
        )

    def exit_agents(
        self,
        agent_ids: Optional[Sequence[str]] = None,
        *,
        all_agents: bool = False,
        to_sol: Optional[bool] = None,
    ) -> FleetBatch:
        """`POST /v1/agents/batch/exit`. Exit many agents at once.

        Each listed agent is halted, its position closed and its wallet swept
        to the owner's own wallet, through the same detached, mandate-enforced
        exit as `exit_agent`. One agent failing does not stop the others.
        Pass `agent_ids`, or `all_agents=True` for every agent of this account
        that has a managed wallet; not both.

        The destination is locked to the owner's wallet by the server and
        cannot be named. The batch keeps running after the response, so a
        `running` item is not lost: poll `get_batch(batch.batch_id)`. Needs a
        `trade` key. Takes the fund timeout.

        `to_sol` applies to every agent of the batch, as in `exit_agent`;
        omitted, each agent's own `exit_to_sol` setting decides.
        """
        body = dict(_batch_target(agent_ids, all_agents))
        body.update(_to_sol_body(to_sol))
        return FleetBatch.from_dict(
            self._request(
                "POST",
                "/v1/agents/batch/exit",
                body=body,
                timeout=self.fund_timeout,
            )
        )

    def withdraw_agents(
        self, agent_ids: Optional[Sequence[str]] = None, *, all_agents: bool = False
    ) -> FleetBatch:
        """`POST /v1/agents/batch/withdraw`. Sweep many agent wallets' spendable SOL home.

        The agents keep running; positions stay open. Same targeting and
        polling as `exit_agents`. Needs a `trade` key. Takes the fund timeout.
        A withdrawal swaps nothing: it moves the spendable SOL only, so there is
        no `to_sol` here (an exit's leftover tokens exist only once a position
        is closed).
        """
        return FleetBatch.from_dict(
            self._request(
                "POST",
                "/v1/agents/batch/withdraw",
                body=_batch_target(agent_ids, all_agents),
                timeout=self.fund_timeout,
            )
        )

    def claim_agents(
        self,
        agent_ids: Optional[Sequence[str]] = None,
        *,
        all_agents: bool = False,
        destination: Optional[str] = None,
    ) -> FleetBatch:
        """`POST /v1/agents/batch/claim`. Collect many agents' fees at once.

        Each listed agent claims through the same mandate-enforced claim as
        `collect_fees`, with its performance fee taken exactly as one claim
        takes it. Pass `agent_ids`, or `all_agents=True` for every managed
        agent of this account that holds an open position; not both.

        `destination` is `connected` (the server default here: the fees reach
        the owner's own wallet, resolved by the server) or `agent` (keep them
        in each agent's wallet). An EVM agent's claim always stays in its
        agent wallet (its funds leave only through Withdraw), and its item's
        `result` carries `kept_in_agent_wallet`.

        An agent that cannot claim is an item with `outcome` `skipped` and
        code `nothing_to_collect`, with a sentence saying why (no open
        position, Ponk Clouds fees grow the position, a stopped EVM agent, a
        You sign agent); nothing was sent for it. An item sent and not
        confirmed is `unknown` with code `outcome_unknown` and the signature
        in its `error`: never claim it again before reading its state. One
        agent failing does not stop the others. Needs a `trade` key. Takes
        the fund timeout.
        """
        if destination is not None and destination not in ("agent", "connected"):
            raise ValueError("destination must be 'agent' or 'connected', got {0!r}".format(destination))
        body = dict(_batch_target(agent_ids, all_agents))
        if destination is not None:
            body["destination"] = destination
        return FleetBatch.from_dict(
            self._request(
                "POST",
                "/v1/agents/batch/claim",
                body=body,
                timeout=self.fund_timeout,
            )
        )

    def get_batch(self, batch_id: str) -> FleetBatch:
        """`GET /v1/agents/batch/{batch_id}`. The latest state of a batch this account started.

        Another account's batch id is 404, like a missing one. A finished
        batch is kept for 30 minutes.
        """
        return FleetBatch.from_dict(
            self._request("GET", "/v1/agents/batch/{0}".format(_seg(batch_id)))
        )

    def fleet(self, offset: Optional[int] = None, limit: Optional[int] = None) -> Fleet:
        """`GET /v1/agents/fleet?offset&limit`. One page of every agent with its wallet,
        mandate expiry and value.

        `limit` defaults to 25 and is clamped to 1 to 100 on the server. Pass
        the page's `next_offset` as `offset` for the next one, or use
        `iter_fleet` / `fleet_all`.
        """
        return Fleet.from_dict(
            self._request("GET", "/v1/agents/fleet", params={"offset": offset, "limit": limit})
        )

    def iter_fleet(self, limit: Optional[int] = None) -> Iterator[FleetRow]:
        """Every fleet row, following `next_offset` page by page.

        One request per page, made only when the previous page is used up.
        """
        offset: Optional[int] = None
        while True:
            page = self.fleet(offset=offset, limit=limit)
            for row in page.rows:
                yield row
            if page.next_offset is None or page.next_offset == offset:
                return
            offset = page.next_offset

    def fleet_all(self, limit: Optional[int] = None) -> List[FleetRow]:
        """`iter_fleet` collected into a list."""
        return list(self.iter_fleet(limit=limit))

    def create_agent_wallet(self, agent_id: str) -> AgentWalletCreated:
        """`POST /v1/agents/{id}/wallet`. Create the agent's own managed wallet.

        Idempotent: an agent that already has one gets it back with
        `created=False`. An empty wallet grants no authority; nothing signs
        from it until the owner signs a custody mandate in the app, which a
        key cannot do. Needs a `trade` key.
        """
        return AgentWalletCreated.from_dict(
            self._request("POST", "/v1/agents/{0}/wallet".format(_seg(agent_id)))
        )

    # -- EVM chains: Ethereum, Arbitrum, Base, BNB Chain, Robinhood Chain -----

    def evm_chains(self, *, public: bool = True) -> EvmChains:
        """`GET /public/evm/chains`. Every chain, its gas coin and its venues.

        No key needed. `public=False` reads the `/v1` twin,
        `GET /v1/evm/chains`: the same body on the API key's budget instead
        of the per-IP limit. That switch means the same on every EVM read.
        """
        return EvmChains.from_dict(self._request("GET", _evm_prefix(public) + "/chains"))

    def evm_pools(
        self, chain: str, *, venue: Optional[str] = None, public: bool = True
    ) -> EvmBoard:
        """`GET /public/evm/{chain}/board?venue=`. One chain's pool board.

        `chain` is `ethereum`, `arbitrum`, `base`, `bsc`, `robinhood` or `elysium`.
        `venue` keeps one venue's pools (an id from `ponk.evm.EVM_VENUES`
        that runs on that chain; any other raises `PonkBadRequestError`).
        Each `EvmPool` carries its CAIP id, fee tier, whether the fee is
        dynamic, TVL, volume and LP fees per window, the farm (`token`,
        `live`, `apr_pct`) and `flags()`. The board is a snapshot the server
        refreshes by itself, so the call reads no chain; `EvmBoard.ready` is
        false, with no pools, until its first read has finished. The rows
        come unsorted: order them yourself, for example by `p.fees.h24`.
        """
        return EvmBoard.from_dict(
            self._request(
                "GET",
                "{0}/{1}/board".format(_evm_prefix(public), _seg(chain)),
                params={"venue": venue},
            )
        )

    def evm_pool(self, pool_id: str, *, public: bool = True) -> EvmPool:
        """`GET /public/evm/pools/{id}`. One pool by its CAIP id.

        `pool_id` is `eip155:<chainId>:0x<address>`, or the four part form
        for a Uniswap v4, PancakeSwap Infinity CL or Infinity Bin pool
        (`ponk.evm.pool_id`, `ponk.evm.v4_pool_id`). An id that is not one
        raises `PonkBadRequestError`, an unknown pool `PonkNotFoundError`.
        """
        return EvmPool.from_dict(
            self._request("GET", "{0}/pools/{1}".format(_evm_prefix(public), _seg(pool_id)))
        )

    def evm_token(self, token_id: str, *, public: bool = True) -> EvmToken:
        """`GET /public/evm/tokens/{id}`. One token by its CAIP id.

        The zero address is the chain's gas coin (`ponk.evm.native_token_id`),
        whose `price_usd` is the ETH or BNB price. Use it to turn the base
        unit amounts of `Withdrawal.received` into whole tokens.
        """
        return EvmToken.from_dict(
            self._request("GET", "{0}/tokens/{1}".format(_evm_prefix(public), _seg(token_id)))
        )

    def evm_open_cost(
        self,
        chain: str,
        dex: str,
        *,
        pool: Optional[str] = None,
        stake: Optional[bool] = None,
        public: Optional[bool] = None,
        shape: Optional[str] = None,
        ranges: Any = None,
        amount_usd: Optional[float] = None,
        range_pct: Optional[float] = None,
        side: Optional[str] = None,
        width_ticks: Optional[int] = None,
        agent: Optional[str] = None,
    ) -> EvmOpenCost:
        """`GET /v1/evm/{chain}/open-cost?dex=&pool=&stake=`. What the first open costs.

        The measured gas of the first open at the live fee, the reserve kept
        back for the exit, the least the agent wallet must hold, and ponk's
        two fee rates. With an API key this reads the `/v1` route, which
        states the rates an agent YOU create pays (an activation fee on the
        first open, once, and a performance fee on fees earned). Without a
        key, or with `public=True`, it reads `GET /public/evm/{chain}/open-cost`,
        which states the rates of an agent created on ponk.exchange.

        `stake` defaults to true on the server where the venue has a farm,
        because a staked open costs more gas. A venue that does not run on
        `chain` raises `PonkUnprocessableError`.

        `exit_fee_bps` is the exit fee on what an agent that has opened a
        position sends you, taken in kind, lower for a wallet holding $PONK,
        0 while the fee is switched off.

        A SHAPE QUOTE: `shape` (one of `ponk.evm.SHAPES`), with `ranges`
        (`"auto"` or 1 to 7), `amount_usd` (the deposit), `range_pct`
        (PERCENT either side of the price, 1 to 50, default 5), `side`
        (`below` or `above` for a one-sided band), `width_ticks` (an existing
        position's width) or `agent` (one of your agents: its live position's
        width and value), adds `shape` to the answer: the count of ranges the
        agent would open now (`ranges`, `ranges_asked`), whether this venue
        holds a shape as several ranges (`several_ranges`), the gas of
        opening and later closing each count (`entry_cost`) against the 3%
        limit, and a `note`. Read where shapes are switched on; otherwise the
        answer carries no `shape`.
        """
        if public is None:
            public = not self.api_key
        return EvmOpenCost.from_dict(
            self._request(
                "GET",
                "{0}/{1}/open-cost".format(_evm_prefix(public), _seg(chain)),
                params={
                    "dex": dex,
                    "pool": pool,
                    "stake": None if stake is None else ("true" if stake else "false"),
                    "shape": shape,
                    "ranges": None if ranges is None else str(ranges),
                    "amount_usd": amount_usd,
                    "range_pct": range_pct,
                    "side": side,
                    "width_ticks": width_ticks,
                    "agent": agent,
                },
            )
        )

    def create_evm_agent(
        self,
        *,
        name: str,
        wallet_address: str,
        chain: str,
        dex: str,
        pool_address: str,
        dry_run: bool,
        strategy: Optional[str] = None,
        down_pct: Optional[float] = None,
        up_pct: Optional[float] = None,
        config: Optional[Mapping[str, Any]] = None,
        stake: Optional[bool] = None,
        withdrawal_address: Optional[str] = None,
        shape: Optional[str] = None,
        shape_ranges: Any = None,
    ) -> Agent:
        """`POST /v1/agents`. Create an agent on an EVM chain.

        `wallet_address` is still your Solana login wallet: it is the account
        the key belongs to. `chain` is `ethereum`, `arbitrum`, `base`, `bsc`
        or `robinhood`, `dex` a venue that runs there, and `pool_address` the
        pool's CAIP id on that same chain (`EvmPool.address`). The agent
        opens its own position; an existing one cannot be adopted.

        The strategy ids are the Solana ones:

        * On a range venue (Uniswap v3 and v4, PancakeSwap v3, Infinity CL
          and Infinity Bin, Aerodrome Slipstream) give the range as `down_pct`
          and `up_pct`, POSITIVE FRACTIONS (0.05 is 5% either side).
          `strategy` defaults to `bin_rebalancer`;
          `conservative_bin_rebalancer` works the same way with your own
          `config`. On PancakeSwap Infinity Bin the fees compound inside the
          bins, so the agent claims and recenters there and never compounds.
        * On a full-range venue (`uniswap_v2`, `pancakeswap_v2`,
          `aerodrome_classic`) there is no range: the agent is
          `fee_collector`, compound and hold, and that is the default there.
        * Pass `config` to send your own strategy config instead, exactly as
          for a Solana tick venue (a range is `range_pct: {down_pct, up_pct}`).
          Degen Mode (`entry_agent`) is not offered on an EVM venue.

        A ONE-SIDED range is one side at 0: `up_pct=0` puts the whole band
        below the price, `down_pct=0` above it.

        `shape` is the liquidity shape on a range venue: `spot` (one even
        range, the default), `curve` (heaviest at the price), `bid_ask`
        (heaviest at the edges) or `spot_bid_ask` (half of each); it is
        written to the config as `liquidity_shape` (`ponk.evm.with_shape`).
        On Uniswap v3 on Arbitrum, Ethereum and Robinhood Chain, Uniswap v4 on
        Arbitrum and Ethereum, PancakeSwap v3 and Infinity CL on BNB Chain and
        Aerodrome Slipstream on Base (`ponk.evm.SHAPE_VENUES`) a shape other
        than Spot opens as several ranges managed as one position:
        `shape_ranges` is `"auto"` (the default with a shape: the count is
        chosen from live gas at the open so that opening and later closing
        stays within 3% of the deposit) or 1 to 7. On any other range venue
        the agent keeps the shape and opens one range. A shaped PancakeSwap
        v3 or Slipstream position may be held unstaked where staked shapes
        are not on; the agent's answer says which. `evm_open_cost` with
        `shape` and `amount_usd` quotes the count and its gas before you
        create. A full-range venue takes no shape: `ValueError` here.

        `stake=True` stakes the position for farm rewards: CAKE on
        `pancakeswap_v3`, AERO on Aerodrome. On Aerodrome a staked position
        earns AERO INSTEAD of swap fees, so choose it knowingly.
        `withdrawal_address` is the EVM address you intend withdrawals to go
        to, EIP-55 mixed case; it is a hint, and the mandate you sign is what
        binds it.

        `dry_run` is required, as on `create_agent`. An agent created here
        pays the API rates for its whole life: an activation fee on its first
        open, once, and a performance fee on the fees it earns
        (`Agent.activation_fee_bps`, `Agent.managed_fee_bps`).

        NOTHING IS FUNDED OR SIGNED BY THIS CALL. The agent acts only after
        you sign its mandate with your own wallets on ponk.exchange (two
        signatures: the Solana login wallet, then the EVM wallet that will
        receive withdrawals) and send the chain's gas coin to its address:

            from ponk import fund_link

            agent = client.create_evm_agent(...)
            print(fund_link(agent.id, chain=agent.chain))
            print(client.create_agent_wallet(agent.id).address)

        A refusal is `PonkUnprocessableError` with a plain sentence: the venue
        is not on that chain, the pool is not a pool of that venue, a v4 hook
        an agent cannot use, a range strategy on a full-range venue.
        """
        if not _evm.is_evm_chain(chain):
            raise ValueError(
                "chain must be one of {0}, got {1!r}. For a Solana agent use "
                "create_agent.".format(", ".join(_evm.EVM_CHAINS), chain)
            )
        shaped = shape is not None or shape_ranges is not None
        if shaped and _evm.is_full_range_venue(dex):
            raise ValueError(
                "{0} is a full-range venue: a position there is a share of the whole pool "
                "and takes no shape".format(dex)
            )
        if shape_ranges is not None and not _evm.is_shape_venue(dex, chain):
            raise ValueError(
                "{0} on {1} opens one range, so shape_ranges does not apply there. "
                "Shapes open as several ranges on Uniswap v3 on Arbitrum, Ethereum and "
                "Robinhood Chain, Uniswap v4 on Arbitrum and Ethereum, PancakeSwap v3 and "
                "Infinity CL on BNB Chain, and Aerodrome Slipstream on Base.".format(dex, chain)
            )
        if config is not None:
            if down_pct is not None or up_pct is not None:
                raise ValueError("pass a range as down_pct and up_pct, or your own config, not both")
            built: Dict[str, Any] = dict(config)
            if stake is not None:
                merged = dict(built.get("evm") or {})
                merged["stake"] = bool(stake)
                built["evm"] = merged
            if strategy is None:
                strategy = built.get("kind")
            if not strategy:
                raise ValueError("strategy is required with your own config")
        elif _evm.is_full_range_venue(dex):
            if down_pct is not None or up_pct is not None:
                raise ValueError(
                    "{0} is a full-range venue: a position there has no range, so "
                    "leave down_pct and up_pct out".format(dex)
                )
            strategy = strategy or "fee_collector"
            built = (
                _evm.full_range_config(stake=stake)
                if strategy == "fee_collector"
                else {"kind": strategy}
            )
        else:
            if down_pct is None or up_pct is None:
                raise ValueError(
                    "a range venue needs down_pct and up_pct, as fractions (0.05 is 5%), "
                    "or your own config"
                )
            strategy = strategy or "bin_rebalancer"
            built = _evm.range_config(down_pct, up_pct, strategy=strategy, stake=stake)
        if shaped:
            built = _evm.with_shape(built, shape, shape_ranges=shape_ranges, strategy=strategy)
        return self.create_agent(
            name=name,
            wallet_address=wallet_address,
            dex=dex,
            strategy=strategy,
            config=built,
            pool_address=pool_address,
            dry_run=dry_run,
            chain=chain,
            withdrawal_address=withdrawal_address,
        )

    def set_stake_rewards(self, agent_id: str, stake: bool) -> Agent:
        """`PATCH /v1/agents/{id}/config` with `{"evm": {"stake": stake}}`.

        Turn staking for farm rewards on or off for an EVM agent on
        `pancakeswap_v3`, `aerodrome_slipstream` or `aerodrome_classic`.
        Applies from the next open or recenter and moves nothing now. Any
        other venue raises `PonkUnprocessableError`.
        """
        return self.update_config(agent_id, _evm.stake_config(stake))

    def copilot_evm_plan(
        self,
        text: str,
        *,
        shape: Optional[str] = None,
        one_sided: Optional[str] = None,
    ) -> EvmPlan:
        """`POST /copilot/evm/plans`. Plan one sentence that names an EVM chain.

            plan = ponk.copilot_evm_plan("$200 in the top 5 bnb pools")
            plan.total_usd, plan.chains, plan.legs

        The grammar is closed and deterministic, with no language model:
        dollars (`$200`, `200 usd`, `$1.5k`), a pool count (`top 5`,
        `3 pools`, 1 to 10 per chain), one or more chains (`bnb`, `arbitrum`,
        `base`, `elysium`, `ethereum`, `robinhood`, `solana`), optional venues
        (`pancakeswap v3`, `uniswap v4`, `aerodrome slipstream`), risk
        (`steady`, `balanced`, `aggressive`: a 6%, 3% and 1% range) or a
        range (`8%`). One amount
        is the whole budget, split evenly across the chains named, or one
        amount goes in front of each chain (`$60 in bnb and $40 in solana`).
        Amounts are DOLLARS ONLY: SOL, ETH or BNB amounts are refused.

        A shape is part of the sentence (`"$200 in an eth pool, curve
        shape"`, `"..., one sided below"`), or pass `shape` (`spot`, `curve`
        or `bid_ask`, `ponk.evm.PLAN_SHAPES`) and `one_sided` (`below` or
        `above`) and they are appended in the grammar's own words. Curve and
        Bid-Ask open as several ranges managed as one position on the venues
        in `ponk.evm.SHAPE_VENUES`; with no venue named the plan ranks that
        chain's pools of that venue. Each leg then carries `shape`
        (`EvmLegShape`): its kind, the ranges at current gas, the gas of
        opening and later closing them against the 3% limit, and a sentence.
        On any other venue the leg opens one range and says where the shape
        opens as several.

        Answers at once and creates nothing. A sentence it cannot plan comes
        back with `state` `refused` and `refusal` (`code`, `message`), not as
        an exception. Plans last 15 minutes. Needs `session_token` or an API
        key; `fees` on the answer is the fee sentence for that caller.
        """
        return EvmPlan.from_dict(
            self._request(
                "POST",
                "/copilot/evm/plans",
                body={"text": _evm_plan_sentence(text, shape, one_sided)},
                session_only=True,
            )
        )

    def copilot_evm_get_plan(self, plan_id: str) -> EvmPlan:
        """`GET /copilot/evm/plans/{id}`. The same plan, readable only by its maker."""
        return EvmPlan.from_dict(
            self._request(
                "GET", "/copilot/evm/plans/{0}".format(_seg(plan_id)), session_only=True
            )
        )

    def copilot_evm_start(self, plan_id: str) -> EvmPlan:
        """`POST /copilot/evm/plans/{id}/start`. Create one agent per leg.

        MOVES NO MONEY. The plan comes back with `state` `started`, `agents`
        (each with its `agent_id` and the amount of the chain's coin to send
        it, or `created` false with the sentence that says why),
        `sign_urls`, the ponk.exchange pages where your own wallets sign each
        agent's mandate and fund it, and `fleet_id`: the agents form a
        copilot fleet, so `copilot_fleet`, `copilot_stop_fleet` and
        `copilot_tighten_stop` act on them. A second start returns the same
        answer and creates nothing. Needs a `trade` key or a wallet session;
        agents started with a key pay the API rates. Takes the fund timeout.
        """
        return EvmPlan.from_dict(
            self._request(
                "POST",
                "/copilot/evm/plans/{0}/start".format(_seg(plan_id)),
                timeout=self.fund_timeout,
                session_only=True,
            )
        )

    def evm_fleet(self) -> EvmFleet:
        """`GET /agents/evm/fleet`. Every EVM agent you own and what each needs.

        Each row has the agent's own address, its mandate status and expiry,
        and `needs`: `authorize_and_fund`, `authorize`,
        `funding_or_waiting_to_open` or `nothing`. `sign_urls` are the pages
        that fund and authorize the ones still running. `fleet()` lists the
        same agents beside the Solana ones, with wallet and performance.
        Needs `session_token` or an API key.
        """
        return EvmFleet.from_dict(self._request("GET", "/agents/evm/fleet", session_only=True))

    # -- the copilot (wallet session, or an API key) ---------------------------

    def copilot_parse(self, text: str) -> CopilotParse:
        """`POST /copilot/parse`. Read one sentence with ponk's closed grammar.

        Pure on the server: reads nothing, writes nothing. `ok` false carries
        `refusal` (a `code`, a sentence, the words not understood and example
        sentences that do parse). No language model runs anywhere. Needs
        `session_token` or an API key.
        """
        return CopilotParse.from_dict(
            self._request("POST", "/copilot/parse", body={"text": text}, session_only=True)
        )

    def copilot_plan(self, text: str) -> CopilotPlan:
        """`POST /copilot/plans`. Start building a plan from one sentence.

        Returns at once with `state` `building`; poll `copilot_get_plan` (or
        use `copilot_wait`). A sentence that does not parse, or that stops or
        shows a fleet rather than planning one, raises
        `PonkUnprocessableError` with the parser's sentence. Creates nothing
        and moves nothing. Plans last 15 minutes.

        The risk words are the app's: `steady` (also `careful`, `safe`,
        `conservative`), `balanced` and `aggressive`, a 6%, 3% and 1% range.
        A sentence that names no count plans one agent. A pair or a token you
        name is planned in rank order, a weak pool carrying a warning on its
        leg rather than being dropped. The plan covers Meteora DLMM, Meteora
        DAMM v2 (a fee collector on a pool share), Orca and Raydium. A
        refusal with code `no_pool` carries `skipped`: up to 20 pools looked
        at, each with `address`, `pair` and `reason`.
        """
        return CopilotPlan.from_dict(
            self._request("POST", "/copilot/plans", body={"text": text}, session_only=True)
        )

    def copilot_get_plan(self, plan_id: str) -> CopilotPlan:
        """`GET /copilot/plans/{id}`. The plan, its progress and its replay."""
        return CopilotPlan.from_dict(
            self._request("GET", "/copilot/plans/{0}".format(_seg(plan_id)), session_only=True)
        )

    def copilot_replay(self, plan_id: str) -> CopilotPlan:
        """`POST /copilot/plans/{id}/replay`. Replay every leg over the last 30 days.

        The replay runs on the server; poll the plan until `replay.state` is
        `done`. A repeat while it runs or after it finished returns the plan
        as it is. Read `replay.result` as sent: net, holding and net against
        holding side by side. It is one past window, not a forecast.
        """
        return CopilotPlan.from_dict(
            self._request(
                "POST", "/copilot/plans/{0}/replay".format(_seg(plan_id)), session_only=True
            )
        )

    def copilot_wait(
        self,
        plan_id: str,
        *,
        replay: bool = True,
        timeout: float = 300.0,
        sleep: Any = None,
    ) -> CopilotPlan:
        """Poll a plan until it is ready (and replayed, with `replay=True`) or refused.

        Starts the replay once the plan is ready when it has not run. Returns
        the last read when `timeout` seconds pass, so check `state` and
        `replay.state` rather than assuming it finished. `sleep` defaults to
        `time.sleep` and is a parameter for tests.
        """
        import time

        pause = sleep or time.sleep
        deadline = time.monotonic() + timeout
        asked = False
        while True:
            plan = self.copilot_get_plan(plan_id)
            rstate = plan.replay.state if plan.replay else None
            if plan.state == "ready" and replay and rstate == "idle" and not asked:
                asked = True
                self.copilot_replay(plan_id)
                continue
            settled = plan.state in ("refused", "expired") or (
                plan.state == "ready" and (not replay or rstate == "done")
            )
            if settled or time.monotonic() >= deadline:
                return plan
            pause(max((plan.poll_after_ms or 2000) / 1000.0, 1.0))

    def copilot_start(self, plan_id: str) -> CopilotStart:
        """`POST /copilot/plans/{id}/start`. Create the agents and prepare the funding.

        The agents are created in dry run, each with its own empty managed
        wallet, and the funding comes back as UNSIGNED transfers from your
        wallet (`funding`, a `FundPlan`) plus `sign_url`, the ponk.exchange
        page where your wallet signs them and then one custody mandate per
        agent (`mandate_queue`). NOTHING MOVES until your wallet signs; this
        client never signs. A plan starts at most once: a repeat returns
        `already_started` with the existing `fleet_id`. Takes the fund timeout.
        """
        return CopilotStart.from_dict(
            self._request(
                "POST",
                "/copilot/plans/{0}/start".format(_seg(plan_id)),
                timeout=self.fund_timeout,
                session_only=True,
            )
        )

    def copilot_fleets(self) -> List[CopilotFleetSummary]:
        """`GET /copilot/fleets`. Every fleet this wallet started from a plan."""
        return CopilotFleetSummary.from_list(
            self._request("GET", "/copilot/fleets", session_only=True)
        )

    def copilot_fleet(self, fleet_id: str) -> CopilotFleet:
        """`GET /copilot/fleets/{id}`. The fleet live: totals, the stop now, every agent.

        USD figures the server could not price are `None`, never zero, and
        `totals["unvalued"]` counts the agents left out of the totals. A
        Perpetuals fleet (`kind` `perp`) carries its agents in `perp`.
        """
        return CopilotFleet.from_dict(
            self._request("GET", "/copilot/fleets/{0}".format(_seg(fleet_id)), session_only=True)
        )

    def copilot_stop_fleet(self, fleet_id: str) -> FleetBatch:
        """`POST /copilot/fleets/{id}/stop`. Close every agent in this fleet.

        Each agent of this fleet only is stopped, its position closed and its
        own wallet swept to your linked wallet through the managed exit under
        the mandate you signed; the destination cannot be named. The exits run
        detached: a `running` item is still going, not failed, and
        `copilot_fleet` shows where each agent got to, and its `exit` names
        every agent whose exit failed. On a fleet that is `stopping` with
        failed exits, calling this again retries ONLY those exits; on a
        stopped fleet it answers 409. Takes the fund timeout.

        On a Perpetuals fleet each agent closes its position, settles and
        withdraws the rest to the address proven in its own authorization,
        over its next ticks (`running` items); a practice agent closes its
        practice position and pauses.
        """
        return FleetBatch.from_dict(
            self._request(
                "POST",
                "/copilot/fleets/{0}/stop".format(_seg(fleet_id)),
                timeout=self.fund_timeout,
                session_only=True,
            )
        )

    def copilot_tighten_stop(self, fleet_id: str, drawdown_pct: float) -> CopilotFleetSummary:
        """`POST /copilot/fleets/{id}/stop-rule`. Make the fleet stop tighter.

        `drawdown_pct` is percent below what went in, 1 to 50. Only a tighter
        (smaller) stop than the current one is accepted, and only while the
        fleet is active: a looser one raises `PonkUnprocessableError`.
        """
        return CopilotFleetSummary.from_dict(
            self._request(
                "POST",
                "/copilot/fleets/{0}/stop-rule".format(_seg(fleet_id)),
                body={"drawdown_pct": drawdown_pct},
                session_only=True,
            )
        )

    def copilot_tighten_agent_stops(self, fleet_id: str, stop_pct: float) -> PerpFleetStop:
        """`POST /copilot/fleets/{id}/stop-rule` with `stop_pct`. Every open
        Perpetuals agent of the fleet moves its own stop to `stop_pct` percent
        from the price, closer only.

        Each agent says what it did in `PerpFleetStop.answers` (`ok` and a
        sentence: a stop that is not tighter is left where it is). Only on a
        Perpetuals fleet that is active; an LP fleet answers 422. `stop_pct`
        is more than 0 and under 90. Needs a `trade` key or a wallet session.
        """
        return PerpFleetStop.from_dict(
            self._request(
                "POST",
                "/copilot/fleets/{0}/stop-rule".format(_seg(fleet_id)),
                body={"stop_pct": stop_pct},
                session_only=True,
            )
        )

    def copilot_pause_fleet(self, fleet_id: str) -> FleetBatch:
        """`POST /copilot/fleets/{id}/pause`. Pause every agent of an active fleet.

        One batch item per agent. A paused Perpetuals agent opens nothing new
        and keeps its resting stop and Liquidation Guard. A fleet that is
        closing or closed answers 409. Needs a `trade` key or a wallet session.
        """
        return FleetBatch.from_dict(
            self._request(
                "POST", "/copilot/fleets/{0}/pause".format(_seg(fleet_id)), session_only=True
            )
        )

    def copilot_resume_fleet(self, fleet_id: str) -> FleetBatch:
        """`POST /copilot/fleets/{id}/resume`. Resume every agent of an active fleet."""
        return FleetBatch.from_dict(
            self._request(
                "POST", "/copilot/fleets/{0}/resume".format(_seg(fleet_id)), session_only=True
            )
        )

    # -- Perpetuals on Hyperliquid (0.18.0) ----------------------------------

    def perp_markets(
        self,
        q: Optional[str] = None,
        *,
        sort: Optional[str] = None,
        limit: Optional[int] = None,
    ) -> PerpBoard:
        """`GET /public/perp/markets`. Every Hyperliquid Perpetuals market.

        No key needed. `q` keeps coins starting with that text (an exact coin
        leads); `sort` is one of `ponk.perpetuals.MARKET_SORTS` (`volume` by
        default), largest first, a market whose figure is unknown last. From
        one server read of Hyperliquid refreshed every 5 seconds; `stale` and
        `last_error` say when the read is older. A server with Perpetuals
        reads switched off answers 503 (`perp_reads_off`).
        """
        return PerpBoard.from_dict(
            self._request(
                "GET", "/public/perp/markets", params={"q": q, "sort": sort, "limit": limit}
            )
        )

    def perp_market(self, market: str) -> PerpMarketRead:
        """`GET /public/perp/markets/{id}`. One market, by `perp:hyperliquid:BTC`
        or the bare coin (`BTC`). An unlisted one raises `PonkNotFoundError`."""
        return PerpMarketRead.from_dict(
            self._request("GET", "/public/perp/markets/{0}".format(_seg(market)))
        )

    def perp_candles(
        self, market: str, interval: Optional[str] = None, bars: Optional[int] = None
    ) -> PerpCandles:
        """`GET /public/perp/markets/{id}/candles`. Price candles, oldest first.

        `interval` is one of `ponk.perpetuals.CANDLE_INTERVALS` (`1h` by
        default), `bars` 1 to 5000 (200 by default; fewer reach back at 1w
        and 1M, and more is a 400). No key needed.
        """
        return PerpCandles.from_dict(
            self._request(
                "GET",
                "/public/perp/markets/{0}/candles".format(_seg(market)),
                params={"interval": interval, "bars": bars},
            )
        )

    def perp_funding_history(self, market: str, days: Optional[int] = None) -> PerpFundingHistory:
        """`GET /public/perp/markets/{id}/funding`. Applied hourly funding over
        `days` (1 to 30, 7 by default), oldest first. No key needed."""
        return PerpFundingHistory.from_dict(
            self._request(
                "GET",
                "/public/perp/markets/{0}/funding".format(_seg(market)),
                params={"days": days},
            )
        )

    def perp_wallet(self, address: str) -> PerpWallet:
        """`GET /public/wallets/{address}/perp`. A 0x wallet's Hyperliquid
        account and open positions, read now (cached 5 seconds). No key."""
        return PerpWallet.from_dict(
            self._request("GET", "/public/wallets/{0}/perp".format(_seg(address)))
        )

    def perp_wallet_pnl(self, address: str) -> PerpWalletPnl:
        """`GET /public/wallets/{address}/perp/pnl`. A 0x wallet's Perpetuals
        PnL over 30 days, per market and in total, from its own fills. Funding
        is not in these figures. No key."""
        return PerpWalletPnl.from_dict(
            self._request("GET", "/public/wallets/{0}/perp/pnl".format(_seg(address)))
        )

    def perp_book(self, market: Optional[str] = None) -> PerpBook:
        """`GET /public/wallets/perp/book`. Who is long and who is short among
        the curated wallets, optionally on one market (a coin or a market id).
        From stored reads only. No key."""
        return PerpBook.from_dict(
            self._request("GET", "/public/wallets/perp/book", params={"market": market})
        )

    def perp_parse(self, text: str) -> PerpParse:
        """`POST /public/perp/parse`. Read one Perpetuals sentence, touching no
        account: an open (`long btc 3x 500 stop 3 tp 10`), a close (`close my
        sol short`) or a stop tightening (`tighten btc stop to 2%`). No key."""
        return PerpParse.from_dict(
            self._request("POST", "/public/perp/parse", body={"text": text})
        )

    def perp_order_book(self, market: str, sig_figs: Optional[int] = None) -> PerpOrderBook:
        """`GET /public/perp/markets/{id}/book`. One market's order book now,
        bids and asks best first, with the mid and the spread.

        `sig_figs` groups prices to 2 to 5 significant figures (Hyperliquid's
        own range, `ponk.perpetuals.BOOK_SIG_FIGS`); left out it is full
        precision. Public, no key. (`perp_book` is the curated wallets' long
        and short book, a different read.)
        """
        if sig_figs is not None and sig_figs not in _perp.BOOK_SIG_FIGS:
            raise ValueError("sig_figs is 2 to 5, or None for full precision")
        return PerpOrderBook.from_dict(
            self._request(
                "GET",
                "/public/perp/markets/{0}/book".format(_seg(market)),
                params={"sigFigs": sig_figs},
            )
        )

    def perp_results(self, market: Optional[str] = None, limit: Optional[int] = None) -> PerpResults:
        """`GET /public/perp/results`. Ponk's live Perpetuals agents' real
        trades, newest first: entry and exit, realized after Hyperliquid's
        trading fees and funding, ROE on the margin. `market` narrows it to
        one (`BTC` or `perp:hyperliquid:BTC`); `limit` is 1 to 100 (50 by
        default). Anonymous unless an owner shows a name. Public, no key.
        """
        if limit is not None and not (1 <= int(limit) <= _perp.MAX_RESULTS):
            raise ValueError("limit is 1 to 100")
        return PerpResults.from_dict(
            self._request("GET", "/public/perp/results", params={"market": market, "limit": limit})
        )

    def perp_agents(self) -> List[PerpAgentRow]:
        """`GET /v1/perp-agents`. Your Perpetuals agents, newest first, each
        with its market, side, leverage, capital, state, realized net and
        newest decision code."""
        return PerpAgentRow.from_list(self._request("GET", "/v1/perp-agents"))

    def perp_agent(self, agent_id: str) -> PerpAgent:
        """`GET /v1/perp-agents/{id}`. The agent as it stands: its trade, its
        Hyperliquid account and position, the newest decision with its reason,
        realized net against the high-water mark, and any exit in progress.
        Another account's agent, or an LP agent, raises `PonkNotFoundError`."""
        return PerpAgent.from_dict(
            self._request("GET", "/v1/perp-agents/{0}".format(_seg(agent_id)))
        )

    def perp_agent_balances(self, agent_id: str) -> PerpAccount:
        """`GET /v1/perp-agents/{id}/balances`. The agent's Hyperliquid account
        now: balances and the open position (size, entry, mark, unrealized
        PnL, margin, margin usage, liquidation price, resting stop). When it
        is not read, `unavailable` says why."""
        return PerpAccount.from_dict(
            self._request("GET", "/v1/perp-agents/{0}/balances".format(_seg(agent_id)))
        )

    def perp_agent_ledger(self, agent_id: str) -> PerpLedger:
        """`GET /v1/perp-agents/{id}/ledger`. Orders (each with its purpose),
        fills with closed PnL and fees, funding payments, Ponk fee transfers
        and withdrawals, newest first."""
        return PerpLedger.from_dict(
            self._request("GET", "/v1/perp-agents/{0}/ledger".format(_seg(agent_id)))
        )

    def perp_agent_decisions(self, agent_id: str) -> List[PerpDecision]:
        """`GET /v1/perp-agents/{id}/decisions`. Why the agent did or did not
        act, newest first: one row per change of decision, so a day of
        holding is one row. At most 200."""
        return PerpDecision.from_list(
            self._request("GET", "/v1/perp-agents/{0}/decisions".format(_seg(agent_id)))
        )

    def perp_agent_exit_card(self, agent_id: str) -> PerpExitCard:
        """`GET /v1/perp-agents/{id}/exit-card`. The closing card: realized
        net after every fee, percent of capital, duration, whether it was
        liquidated. Raises `PonkNotFoundError` until something has closed."""
        return PerpExitCard.from_dict(
            self._request("GET", "/v1/perp-agents/{0}/exit-card".format(_seg(agent_id)))
        )

    def preview_perp_agent(
        self,
        *,
        coin: str,
        direction: str,
        leverage: int,
        capital_usd: Union[str, float, int],
        stop_loss_pct: Union[str, float, int],
        take_profit_pct: Union[str, float, int, None] = None,
        name: Optional[str] = None,
        practice: bool = False,
        confirmation_text: Optional[str] = None,
        break_even: Optional[bool] = None,
        trail: Optional[bool] = None,
        trail_fraction: Optional[float] = None,
        rules: Optional[Mapping[str, Any]] = None,
    ) -> PerpPreview:
        """`POST /v1/perp-agents/preview`. Every create gate on live prices,
        creating nothing.

        Takes exactly what `create_perp_agent` takes. `ok` true carries the
        ticket (size, liquidation price, stop price, loss at the stop) and
        the rates the authorization will state, `warnings` (what the
        confirm step warns about: a crowded side, a thin market, unknown
        funding or volume, above 10x, a stop with little room before
        liquidation), `needs_confirmation` (above 10x OR with the stop-room
        warning, create needs `confirmation_text`) and
        `confirmation_warnings`, the warnings the typed text acknowledges,
        and the stop management (`break_even`, `trail`, `trail_fraction`,
        with `break_even_at_px` and `trail_starts_at_px`, where each step
        would first move the stop).
        Only the server knows the stop-room warning, so read
        `needs_confirmation` here rather than guessing from the leverage.
        `ok` false carries the sentence the gates refused it with (a stop
        at or past the liquidation price is refused, naming a stop that
        would work). With `rules` the preview echoes the set normalised
        (`rules`) and what it warns about (`rule_warnings`).
        """
        return PerpPreview.from_dict(
            self._request(
                "POST",
                "/v1/perp-agents/preview",
                body=_perp_body(
                    coin,
                    direction,
                    leverage,
                    capital_usd,
                    stop_loss_pct,
                    take_profit_pct,
                    name,
                    practice,
                    confirmation_text,
                    break_even,
                    trail,
                    trail_fraction,
                    rules,
                ),
            )
        )

    def create_perp_agent(
        self,
        *,
        coin: str,
        direction: str,
        leverage: int,
        capital_usd: Union[str, float, int],
        stop_loss_pct: Union[str, float, int],
        take_profit_pct: Union[str, float, int, None] = None,
        name: Optional[str] = None,
        practice: bool = False,
        confirmation_text: Optional[str] = None,
        break_even: Optional[bool] = None,
        trail: Optional[bool] = None,
        trail_fraction: Optional[float] = None,
        rules: Optional[Mapping[str, Any]] = None,
    ) -> PerpCreated:
        """`POST /v1/perp-agents`. Create a typed trade as a Perpetuals agent.

        `coin` is a Hyperliquid market's coin (`BTC`), `direction` `long` or
        `short` (the agent never reverses it), `leverage` isolated, 1 up to
        the market's own maximum on Hyperliquid, `capital_usd` the USDC it trades with (at least 10, Hyperliquid's
        smallest order), `stop_loss_pct` the stop in percent from the entry
        (3 for 3%; required, no position runs without one) and
        `take_profit_pct` an optional take-profit. Money figures may be
        strings to keep them exact. `name` defaults to the coin.

        The ticket is built from live prices first; a ticket the gates refuse
        creates nothing and raises `PonkUnprocessableError` with the
        sentence; so is leverage above the market's maximum, with the
        figure, and a stop at or past the liquidation price, naming a stop
        that would work. ABOVE 10X, OR WITH THE STOP-ROOM WARNING (the stop
        is inside liquidation but liquidation is closer than twice the
        stop's distance), the warnings must be acknowledged: preview first,
        show the user the preview's `confirmation_warnings`, have them type
        what is asked and pass it as `confirmation_text`. Above 10x that is
        the sentence "I understand a gap can liquidate me" (compared
        ignoring case, the spacing between words and a closing full stop),
        which acknowledges every warning of the trade; at 10x or less it is
        the agent's name, compared exactly after trimming except its market
        ticker, which compares in any case ("btc" matches "BTC"). Without it
        the server answers 422 with the warnings and creates nothing.
        PREVIEW FIRST is how a client shows the user the warnings: never
        send a `confirmation_text` the user typed without having shown them
        that preview's `confirmation_warnings`. The name acknowledges only
        the warnings this ticket raises (`config.acknowledged`); one raised
        later is acknowledged with `perp_acknowledge`. The user's stop is
        never loosened and Liquidation Guard never moves it: the guard adds
        a stop of its own only when that stop would fire too close to
        liquidation or past it, keeps one, moves only its own, and cancels it
        once the user's stop fires first with room again. Once the trade is in profit the
        agent moves the stop to break-even and then trails it, only ever
        toward profit: `break_even` (at +1R) and `trail` (from +2R,
        `trail_fraction` behind the best price, 0.002 to 0.5, default 0.03)
        are on unless set False. `warnings` says what the
        agent opens with a warning about. Needs a `trade` key; an
        agent created with a key is on the API rates, which `fees` states.

        NOTHING IS SIGNED OR FUNDED BY THIS CALL. The agent trades only once
        its owner authorizes it in the app with their wallet and funds its
        Hyperliquid account (`next` says so). `practice=True` needs neither:
        live mainnet prices, a practice balance, nothing sent.

        `rules` is an optional custom rule set (see `set_perp_agent_rules`);
        with one, `direction` may be `both` and each `open` rule names its
        side. Custom rules are switched off for accounts until Ponk turns
        them on: until then a body with `rules` is refused and nothing is
        created.
        """
        return PerpCreated.from_dict(
            self._request(
                "POST",
                "/v1/perp-agents",
                body=_perp_body(
                    coin,
                    direction,
                    leverage,
                    capital_usd,
                    stop_loss_pct,
                    take_profit_pct,
                    name,
                    practice,
                    confirmation_text,
                    break_even,
                    trail,
                    trail_fraction,
                    rules,
                ),
            )
        )

    def perp_say(
        self, text: str, *, confirm: bool = False, confirmation_text: Optional[str] = None
    ) -> PerpSaid:
        """`POST /v1/perp-agents/say`. One sentence, the same answer as on the
        web, Telegram and the MCP.

        An open (`long btc 3x 500 stop 3`) creates an agent exactly as
        `create_perp_agent` does. A close (`close my sol short`, needs
        `confirm=True`) or a stop tightening (`tighten btc stop to 2%`) goes
        to your one running agent on that market; more than one that fits is
        refused with a sentence naming them, never a guess. An open that
        needs an acknowledgement (above 10x, or at any leverage a stop that
        leaves liquidation closer than twice its distance) answers 422 with
        the warnings first and creates nothing; the same sentence again with
        `confirmation_text` typed by the user acknowledges them: above 10x
        the sentence "I understand a gap can liquidate me", at 10x or less
        the agent's name (its market, like `"BTC"`, in any case). `confirmation_text`
        is sent whenever it is given, at any leverage. `confirm=True` alone
        never acknowledges a warning. Needs a `trade` key. The server parses
        the sentence, so leverage and the stop are checked there.
        """
        body: Dict[str, Any] = {"text": text}
        if confirm:
            body["confirm"] = True
        if confirmation_text is not None:
            body["confirmationText"] = confirmation_text
        return PerpSaid.from_dict(self._request("POST", "/v1/perp-agents/say", body=body))

    def close_perp_agent(self, agent_id: str, *, confirm: bool) -> PerpOwnerAnswer:
        """`POST /v1/perp-agents/{id}/close`. Close the position; the funds stay
        on the agent's Hyperliquid account and it opens nothing new.

        `confirm` must be True, or `ValueError` is raised and nothing is sent.
        Recorded as a request, and the agent is woken to carry it out at
        once rather than at its next scheduled check; it replaces a pending
        stop tightening. Needs a `trade` key.
        """
        _confirmed(confirm, "close the position")
        return PerpOwnerAnswer.from_dict(
            self._request(
                "POST", "/v1/perp-agents/{0}/close".format(_seg(agent_id)), body={"confirm": True}
            )
        )

    def perp_acknowledge(self, agent_id: str, confirmation_text: Optional[str] = None) -> PerpAcknowledged:
        """`POST /v1/perp-agents/{id}/acknowledge`. Acknowledge a warning the
        agent's entry is waiting on.

        When the decision feed says `perp_entry_needs_acknowledgement`
        ("Not opened yet: ..."), prices moved since the agent was set up and
        its trade now raises a warning (liquidation less than twice the stop
        away) that was not acknowledged then; nothing opens until it is.
        Call this first WITHOUT `confirmation_text`: the answer's
        `confirmation_warnings` are the warnings to show the user, and they
        type the sentence "I understand a gap can liquidate me" when
        `high_leverage` is true, otherwise `name`; nothing changes. Then
        call again with `confirmation_text`, exactly as the user typed it,
        never filled in for them. Text that does not match changes nothing
        (`ok` false again). A match records the warnings and the agent opens
        on its next check with the stop the user chose; the stop and every
        other setting stay as they are. Moves no funds. Needs a `trade` key.
        """
        body: Dict[str, Any] = {}
        if confirmation_text is not None:
            body["confirmationText"] = confirmation_text
        return PerpAcknowledged.from_dict(
            self._request(
                "POST",
                "/v1/perp-agents/{0}/acknowledge".format(_seg(agent_id)),
                body=body,
            )
        )

    def tighten_perp_stop(self, agent_id: str, stop_pct: Union[str, float, int]) -> PerpOwnerAnswer:
        """`POST /v1/perp-agents/{id}/stop`. Move the stop closer, never wider.

        `stop_pct` is a percent from the mark, more than 0 and under 90 (2
        for 2%). A stop that is not tighter than the one resting is left
        where it is and the decision feed says so. The agent is woken to
        move it at once. Needs a `trade` key.
        """
        return PerpOwnerAnswer.from_dict(
            self._request(
                "POST",
                "/v1/perp-agents/{0}/stop".format(_seg(agent_id)),
                body={"stopPct": stop_pct},
            )
        )

    def exit_perp_agent(self, agent_id: str, *, confirm: bool) -> PerpExit:
        """`POST /v1/perp-agents/{id}/exit`. Close, settle and withdraw.

        MOVES REAL FUNDS. `confirm` must be True, or `ValueError` is raised
        and nothing is sent. The agent is paused first (its stop and
        Liquidation Guard keep running) and woken at once; over its next
        ticks it closes
        what is open, settles, takes the exit fee only if it ever traded,
        and withdraws the rest to the withdrawal address proven in its
        authorization (`destination`), or as USDC to the owner's Solana
        wallet when the authorization names a Solana payout
        (`solana_payout`); no other address can be named.
        Returns at once: read `perp_agent(id).exit`. An exit already open
        answers that exit. A practice agent holds no funds (422). Needs a
        `trade` key.
        """
        _confirmed(confirm, "close and withdraw")
        return PerpExit.from_dict(
            self._request(
                "POST",
                "/v1/perp-agents/{0}/exit".format(_seg(agent_id)),
                body={"confirm": True},
                timeout=self.fund_timeout,
            )
        )

    # -- 0.21.0: Solana funding and payouts, rules, cards, the hedge --------

    def perp_sol_fund_prepare(
        self, agent_id: str, *, asset: str, amount: Union[str, float, int]
    ) -> PerpSolFundingQuote:
        """`POST /perp-agents/{id}/fund/solana/prepare`. One UNSIGNED Solana
        transaction that deposits `asset` (`SOL` or `USDC`) into the agent's
        own Hyperliquid account as USDC, through Relay.

        `amount` is in the asset, as typed (`"2.5"`). The server refuses,
        before anything is signed, what it can know will fail: the wallet's
        balance (0.01 SOL stays for fees), an agent that is exiting or whose
        authorization lapsed, a practice or testnet agent, another deposit
        in flight, and the limits in `perp_agent(id).sol_funding`. The
        transaction is simulated against live state before it is returned.
        Sign it with the owner's Solana wallet WITHOUT sending it, then call
        `perp_sol_fund_submit`.

        A WALLET SESSION ROUTE: needs `session_token=`, never an API key,
        because the deposit is the owner's own signature. Answers 404 where
        funding from Solana is switched off.
        """
        return PerpSolFundingQuote.from_dict(
            self._request(
                "POST",
                "/perp-agents/{0}/fund/solana/prepare".format(_seg(agent_id)),
                body={"asset": asset, "amount": str(amount)},
                wallet_session=True,
            )
        )

    def perp_sol_fund_submit(
        self, agent_id: str, *, funding_id: str, signed_transaction: str
    ) -> PerpSolFundingSent:
        """`POST /perp-agents/{id}/fund/solana/submit`. Send the deposit the
        owner's wallet signed, once.

        `signed_transaction` is the signed transaction, base64. It must carry
        the prepared instructions unchanged and in order, with the owner's
        signature (a wallet may add its own compute budget or assertions).
        A second submit of the same deposit is refused. `status` `unknown`
        means the send answered with an error and the chain decides: read
        `perp_sol_fundings`, never submit again. Needs `session_token=`.
        """
        return PerpSolFundingSent.from_dict(
            self._request(
                "POST",
                "/perp-agents/{0}/fund/solana/submit".format(_seg(agent_id)),
                body={"fundingId": funding_id, "signedTransaction": signed_transaction},
                wallet_session=True,
                timeout=self.fund_timeout,
            )
        )

    def perp_sol_fundings(self, agent_id: str) -> List[PerpSolDeposit]:
        """`GET /perp-agents/{id}/fund/solana`. Every deposit from a Solana
        wallet into this agent, unsettled ones read first, each with its
        status, sentence and links. Needs `session_token=`."""
        return PerpSolDeposit.from_list(
            self._request(
                "GET",
                "/perp-agents/{0}/fund/solana".format(_seg(agent_id)),
                wallet_session=True,
            )
        )

    def perp_sol_payouts(self, agent_id: str) -> List[PerpSolPayout]:
        """`GET /perp-agents/{id}/payouts/solana`. Every withdrawal this
        agent paid as USDC to the owner's Solana wallet through Circle, with
        its delivery read from the Solana side (`mint_tx` once delivered).
        The same payout is on its withdrawal in `perp_agent_ledger`
        (`solana_payout`). Needs `session_token=`."""
        return PerpSolPayout.from_list(
            self._request(
                "GET",
                "/perp-agents/{0}/payouts/solana".format(_seg(agent_id)),
                wallet_session=True,
            )
        )

    def perp_agent_rules(self, agent_id: str) -> PerpRules:
        """`GET /v1/perp-agents/{id}/rules`. The agent's custom rule set,
        whether rules can be set on it, its direction and largest position.

        Custom rules for Perpetuals agents are switched off for accounts
        until Ponk turns them on; `enabled` says so."""
        return PerpRules.from_dict(
            self._request("GET", "/v1/perp-agents/{0}/rules".format(_seg(agent_id)))
        )

    def set_perp_agent_rules(
        self, agent_id: str, rules: Optional[Mapping[str, Any]]
    ) -> RulesSaved:
        """`PUT /v1/perp-agents/{id}/rules`. Set the agent's custom rule set,
        or remove it with `None`.

        A rule set is `{"rules": [...], "guards": {...}}`: 1 to 12 rules,
        each `{"if": {"all" | "any": [1 to 6 leaves]}, "then": action}`,
        first match wins, an absent metric is false. A leaf is
        `{"metric", "op", "value"}` with `op` one of `gt`, `gte`, `lt`,
        `lte`, `eq`; metrics are `mark_price`, `move_1h_pct`, `move_4h_pct`,
        `move_24h_pct`, `funding_hourly_bps`, `realized_vol_bps`,
        `upnl_usd`, `roi_pct`, `position` (`flat`, `long`, `short`, `eq`
        only), `position_age_secs`, `hour_utc` and
        `secs_since_last_action`. Actions are `open` (`side`, `size_usd`),
        `add` (`size_usd`), `reduce` (`fraction` 0.1 to 0.9), `close`,
        `tighten_stop` (`stop_pct`) and `pause`. `guards` holds
        `cooldown_secs` (60 or more, default 900) and `max_actions_per_day`
        (1 to 48, default 12). Every action goes through the signed mandate,
        the risk checks and Liquidation Guard; a stop only ever tightens.

        A new config version, everything else copied; the agent is woken.
        A hedge takes no rules, and an agent trading `both` sides keeps at
        least one `open` rule. Needs a `trade` key. Answers 404 while rules
        are switched off for accounts.
        """
        return RulesSaved.from_dict(
            self._request(
                "PUT",
                "/v1/perp-agents/{0}/rules".format(_seg(agent_id)),
                body={"rules": dict(rules) if rules is not None else None},
            )
        )

    def validate_custom_rules(
        self,
        target: str,
        config: Mapping[str, Any],
        *,
        direction: Optional[str] = None,
        max_position_usd: Optional[float] = None,
    ) -> RulesCheck:
        """`POST /v1/custom-rules/validate`. A rule set checked exactly as
        create and update check it, creating nothing.

        `target` is `perps` (a Perpetuals rule set, checked against
        `direction`, default `both`, and `max_position_usd` when given) or
        `orders` (an order rule's config, checked against the key's own
        wallet). A refused set raises `PonkBadRequestError` naming the
        field. Answers 404 for a target that is switched off.
        """
        if target not in _perp.RULE_TARGETS:
            raise ValueError("target is perps or orders")
        body: Dict[str, Any] = {"target": target, "config": dict(config)}
        if direction is not None:
            body["direction"] = direction
        if max_position_usd is not None:
            body["maxPositionUsd"] = max_position_usd
        return RulesCheck.from_dict(self._request("POST", "/v1/custom-rules/validate", body=body))

    def order_rules(self) -> OrderRules:
        """`GET /v1/order-rules`. The account's Jupiter order rules, each
        with its last 5 prepared links.

        An order rule never places an order: when its condition holds the
        server prepares the orders it names and notifies the owner with a
        link that signs exactly those, in their own wallet, before it
        expires. Switched off for accounts until Ponk turns it on (404)."""
        return OrderRules.from_dict(self._request("GET", "/v1/order-rules"))

    def create_order_rule(self, name: str, config: Mapping[str, Any]) -> OrderRule:
        """`POST /v1/order-rules`. A new order rule: `name` (1 to 80
        characters) and `config`, `{"watch": mint, "if": {...}, "then":
        {"action": "place", "orders": [...]} | {"action": "cancel", ...},
        "guards": {"cooldown_secs", "max_fires", "link_ttl_secs"}}`. The
        metrics on the watched mint are `price_usd`, `change_5m_pct`,
        `change_1h_pct`, `change_24h_pct`, `mcap_usd` and `hour_utc`; the
        orders take the shapes `plan_orders` takes. The wallet is the key's
        own. Needs a `trade` key."""
        return OrderRule.from_dict(
            self._request("POST", "/v1/order-rules", body={"name": name, "config": dict(config)})
        )

    def update_order_rule(
        self,
        rule_id: str,
        *,
        name: Optional[str] = None,
        config: Optional[Mapping[str, Any]] = None,
        status: Optional[str] = None,
    ) -> OrderRule:
        """`PUT /v1/order-rules/{id}`. Rename it, replace its config, or set
        `status` to `active` or `paused`. Needs a `trade` key."""
        if status is not None and status not in ("active", "paused"):
            raise ValueError("status is active or paused")
        body: Dict[str, Any] = {}
        if name is not None:
            body["name"] = name
        if config is not None:
            body["config"] = dict(config)
        if status is not None:
            body["status"] = status
        return OrderRule.from_dict(
            self._request("PUT", "/v1/order-rules/{0}".format(_seg(rule_id)), body=body)
        )

    def delete_order_rule(self, rule_id: str) -> Dict[str, Any]:
        """`DELETE /v1/order-rules/{id}`. Needs a `trade` key."""
        return self._request("DELETE", "/v1/order-rules/{0}".format(_seg(rule_id)))

    def hedge_preview(
        self,
        *,
        lp_agent_id: Optional[str] = None,
        chain: Optional[str] = None,
        dex: Optional[str] = None,
        pool_address: Optional[str] = None,
        capital_usd: Optional[float] = None,
        deposit_x: Optional[float] = None,
        deposit_y: Optional[float] = None,
        volatile_share: Optional[float] = None,
        ratio: Optional[float] = None,
        leverage: Optional[int] = None,
        practice: Optional[bool] = None,
    ) -> HedgePreview:
        """`POST /v1/agents/hedge/preview`. NOT ENABLED FOR ACCOUNTS YET: the
        hedged LP agent is built and switched off, and every hedge route
        answers 404 (`PonkNotFoundError`) until Ponk turns it on.

        What a short of the LP's volatile token on Hyperliquid would open
        now, for an existing LP agent (`lp_agent_id`) or a pool
        (`chain`, `dex`, `pool_address`, with `capital_usd` or the planned
        `deposit_x` and `deposit_y`). Offered on Meteora DLMM, Orca and
        Raydium pools and on EVM pools. Creates nothing.
        """
        body: Dict[str, Any] = {}
        for key, value in (
            ("lpAgentId", lp_agent_id),
            ("chain", chain),
            ("dex", dex),
            ("poolAddress", pool_address),
            ("capitalUsd", capital_usd),
            ("depositX", deposit_x),
            ("depositY", deposit_y),
            ("volatileShare", volatile_share),
            ("ratio", ratio),
            ("leverage", leverage),
            ("practice", practice),
        ):
            if value is not None:
                body[key] = value
        return HedgePreview.from_dict(self._request("POST", "/v1/agents/hedge/preview", body=body))

    def hedge(self, agent_id: str) -> Hedge:
        """`GET /v1/agents/{id}/hedge`. NOT ENABLED FOR ACCOUNTS YET (404
        until Ponk turns the hedged LP agent on). The LP agent's hedge: the
        link, the exposure, the target, what is left unhedged and the
        hedge's own result."""
        return Hedge.from_dict(self._request("GET", "/v1/agents/{0}/hedge".format(_seg(agent_id))))

    def set_hedge(
        self,
        agent_id: str,
        *,
        enabled: Optional[bool] = None,
        ratio: Optional[float] = None,
        leverage: Optional[int] = None,
        band_pct: Optional[float] = None,
        min_change_usd: Optional[float] = None,
        cooldown_secs: Optional[int] = None,
        practice: Optional[bool] = None,
        capital_usd: Optional[float] = None,
    ) -> HedgeSet:
        """`PUT /v1/agents/{id}/hedge`. NOT ENABLED FOR ACCOUNTS YET (404
        until Ponk turns the hedged LP agent on).

        Turns the LP agent's hedge on, which creates its Perpetuals agent
        (`created`), or changes its settings. `band_pct` is percent of the
        target, 2 to 50; `practice` defaults on. Leverage and practice are
        set when the hedge is made. No money moves here: the hedge agent is
        authorized and funded like any Perpetuals agent. Needs a `trade`
        key.
        """
        body: Dict[str, Any] = {}
        for key, value in (
            ("enabled", enabled),
            ("ratio", ratio),
            ("leverage", leverage),
            ("bandPct", band_pct),
            ("minChangeUsd", min_change_usd),
            ("cooldownSecs", cooldown_secs),
            ("practice", practice),
            ("capitalUsd", capital_usd),
        ):
            if value is not None:
                body[key] = value
        return HedgeSet.from_dict(
            self._request("PUT", "/v1/agents/{0}/hedge".format(_seg(agent_id)), body=body)
        )

    def hedge_off(self, agent_id: str) -> HedgeSet:
        """`DELETE /v1/agents/{id}/hedge`. NOT ENABLED FOR ACCOUNTS YET (404
        until Ponk turns the hedged LP agent on). The short closes on the
        hedge's next tick; its funds stay on the hedge account until they
        are withdrawn. Needs a `trade` key."""
        return HedgeSet.from_dict(
            self._request("DELETE", "/v1/agents/{0}/hedge".format(_seg(agent_id)))
        )

    def exit_fee(self, agent_id: str) -> ExitFeeQuote:
        """`GET /agents/{id}/exit-fee`. What an exit or a withdrawal of this
        LP agent is charged, with the owner's $PONK tier (`ponk_tier`), for
        the confirm step. Read-only. Needs `session_token=`."""
        return ExitFeeQuote.from_dict(
            self._request(
                "GET", "/agents/{0}/exit-fee".format(_seg(agent_id)), wallet_session=True
            )
        )

    def agent_exit_card(self, agent_id: str) -> ExitSnapshot:
        """`GET /agents/{id}/exit-card`. The P&L card of the agent's latest
        exit, the card the app opens once after every close. Raises
        `PonkNotFoundError` before the first exit. Money is float USD or
        `None` (the card prints a dash). A Perpetuals agent answers its
        closing card here instead (read `raw_json`, or
        `perp_agent_exit_card`, which reads it with a key). Needs
        `session_token=`."""
        return ExitSnapshot.from_dict(
            self._request(
                "GET", "/agents/{0}/exit-card".format(_seg(agent_id)), wallet_session=True
            )
        )

    def position_close_card(self, signature: str) -> PositionCloseCard:
        """`GET /positions/close-card/{signature}`. The closing card of a
        position closed from the owner's own wallet, by the close
        transaction's signature. Raises `PonkNotFoundError` for a signature
        this account did not report closing. Needs `session_token=`."""
        return PositionCloseCard.from_dict(
            self._request(
                "GET", "/positions/close-card/{0}".format(_seg(signature)), wallet_session=True
            )
        )

    def copilot_perp_plan(self, text: str, *, practice: bool = False) -> PerpFleetPlan:
        """`POST /copilot/perp/plans`. Plan a fleet of Perpetuals agents from
        one sentence.

            plan = ponk.copilot_perp_plan(
                "put $2,000 across 4 Perpetuals agents, long BTC and ETH, short SOL and HYPE, 3x"
            )

        A closed deterministic grammar, no language model. Missing fields
        take stated defaults, named in `echo`; anything ambiguous is refused
        with one sentence in `refusal`. Every leg goes through the preview's
        gates on live prices, and a leg that fails says why in its `refusal`
        while the rest can still start. Leverage above 10 is asked back by
        the server. A sentence that names pools too is refused: a fleet is
        LP or Perpetuals. Creates nothing. Plans last 15 minutes.

        Planning needs no credential, but only a plan made with one (this
        client's `session_token` or API key) can be started.
        """
        body: Dict[str, Any] = {"text": text}
        if practice:
            body["practice"] = True
        return PerpFleetPlan.from_dict(
            self._request(
                "POST",
                "/copilot/perp/plans",
                body=body,
                session_only=bool(self.session_token or self.api_key),
            )
        )

    def copilot_perp_get_plan(self, plan_id: str) -> PerpFleetPlan:
        """`GET /copilot/perp/plans/{id}`. The same plan again (15 minutes)."""
        return PerpFleetPlan.from_dict(
            self._request(
                "GET",
                "/copilot/perp/plans/{0}".format(_seg(plan_id)),
                session_only=bool(self.session_token or self.api_key),
            )
        )

    def copilot_perp_start(
        self, plan_id: str, *, confirmations: Optional[Mapping[Any, str]] = None
    ) -> PerpFleetPlan:
        """`POST /copilot/perp/plans/{id}/start`. Start the plan as one fleet.

        MOVES NO MONEY. One agent per planned leg, every gate run again on
        fresh prices, as one copilot fleet: the plan comes back `started`
        with `fleet_id`, `agents` and `sign_url`, the fleet page where each
        agent is authorized with its own signature and funded with its own
        transfer, one after another (`signatures` says so). A practice fleet
        needs neither. Starts at most once: a repeat answers the fleet
        already made. A leg with `needs_confirmation` (above 10x, or the
        stop-room warning) starts only with its agent's name, typed by the
        user after the leg's `confirmation_warnings`, in `confirmations`,
        leg index to name (`{"0": "BTC Long 20x"}`,
        the leg's `name` as the plan prints it: market, side, leverage;
        int keys are sent as strings); a missing one answers 422 naming it
        and nothing is made. Needs a `trade` key or a wallet session, of the
        same kind the plan was made with. Takes the fund timeout.
        """
        return PerpFleetPlan.from_dict(
            self._request(
                "POST",
                "/copilot/perp/plans/{0}/start".format(_seg(plan_id)),
                body={"confirmations": {str(k): v for k, v in confirmations.items()}}
                if confirmations
                else {},
                timeout=self.fund_timeout,
                session_only=True,
            )
        )

    # -- agents, more actions (0.6.0) ----------------------------------------

    def rebalance(
        self,
        agent_id: str,
        *,
        new_lower_bin_id: int,
        new_upper_bin_id: int,
        strategy: str,
        max_slippage_bps: Optional[int] = None,
    ) -> RebalanceReceipt:
        """`POST /v1/agents/{id}/rebalance`. Close and reopen a managed agent's range now.

        Managed agents only. The agent's wallet signs under its mandate, which
        bounds the pool, slippage and value. `strategy` is the liquidity shape
        (for example `spot`). `max_slippage_bps` defaults to 50 on the server.
        A second call while one runs gets the running action back, and a
        rebalance within 60 seconds of a confirmed one is refused.

        RETURNING IS NOT SUCCEEDING, as for `compound`: read `signature` and
        `status` on the receipt. Needs a `trade` key. Takes the fund timeout.
        """
        body: Dict[str, Any] = {
            "new_lower_bin_id": new_lower_bin_id,
            "new_upper_bin_id": new_upper_bin_id,
            "strategy": strategy,
        }
        if max_slippage_bps is not None:
            body["max_slippage_bps"] = max_slippage_bps
        return RebalanceReceipt.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/rebalance".format(_seg(agent_id)),
                body=body,
                timeout=self.fund_timeout,
            )
        )

    def collect_fees(self, agent_id: str, destination: Optional[str] = None) -> ActionReceipt:
        """`POST /v1/agents/{id}/collect-fees`. Claim a managed agent's fees now.

        `destination` is `agent` (keep them in the agent wallet so it can
        redeploy them, the server default when omitted) or `connected` (pay
        them out to the owner's wallet). It is a choice, not an address: the
        server resolves the owner's wallet itself. Read `payout` on the
        receipt; `None` means the fees are still in the agent wallet. Needs a
        `trade` key. Takes the fund timeout.
        """
        if destination is not None and destination not in ("agent", "connected"):
            raise ValueError("destination must be 'agent' or 'connected', got {0!r}".format(destination))
        body = {"destination": destination} if destination is not None else None
        return ActionReceipt.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/collect-fees".format(_seg(agent_id)),
                body=body,
                timeout=self.fund_timeout,
            )
        )

    def rename_agent(self, agent_id: str, name: str) -> Agent:
        """`PATCH /v1/agents/{id}`. Rename an agent (1 to 100 characters)."""
        return Agent.from_dict(
            self._request("PATCH", "/v1/agents/{0}".format(_seg(agent_id)), body={"name": name})
        )

    def delete_agent(self, agent_id: str) -> None:
        """`DELETE /v1/agents/{id}`. Delete a finished agent.

        Refused with `PonkConflictError` while the agent still holds an open
        position or a balance: exit and withdraw first. A Perpetuals agent is
        refused while its Hyperliquid account holds an open position or
        $0.01 or more (perpetuals value plus spot USDC), a withdrawal is on
        its way, or the account cannot be read; a practice one, or one never
        authorized, always deletes. Deleting never moves funds. Needs a
        `trade` key.
        """
        self._request("DELETE", "/v1/agents/{0}".format(_seg(agent_id)))

    def agent_proof(self, agent_id: str, hours: Optional[int] = None) -> AgentProof:
        """`GET /v1/agents/{id}/proof?hours=`. What each action cost and earned.

        `hours` defaults to 168 (7 days), clamped to 1 to 720.
        """
        return AgentProof.from_dict(
            self._request(
                "GET", "/v1/agents/{0}/proof".format(_seg(agent_id)), params={"hours": hours}
            )
        )

    def agent_positions(self, agent_id: str) -> AgentPositions:
        """`GET /v1/agents/{id}/positions`. The agent's positions in one shape
        on every chain and venue.

        Each `PositionEnvelope` carries `kind` (`lp`), `venue`, `chain`, `id`
        (the chain's own: a base58 address, or a CAIP id on an EVM chain;
        `None` while nothing is open), `summary` (`status` `open` or `none`,
        and `value_usd`, `cost_basis_usd`, `pnl_usd`, `yield_usd`, each an
        `Observed`: known with its two-decimal value, or absent with the
        reason) and `detail` (`pool`, `geometry` `bins`, `ticks` or
        `pool_share`, `has_range`, `reward_token`). The figures come from the
        same view as `agent_performance`. Any key scope.
        """
        return AgentPositions.from_dict(
            self._request("GET", "/v1/agents/{0}/positions".format(_seg(agent_id)))
        )

    def agent_action(
        self, agent_id: str, action: str, body: Optional[Mapping[str, Any]] = None
    ) -> Dict[str, Any]:
        """`POST /v1/agents/{id}/actions/{action}`. One route for every owner
        action: `claim`, `compound` or `rebalance`.

        It runs exactly what `collect_fees`, `compound` and `rebalance` run,
        on Solana and on EVM agents alike. What it adds is the refusal before
        anything is read from chain: an action the agent's venue cannot do
        (a compound on Ponk Clouds or PancakeSwap Infinity Bin, a recenter on
        a pool share) raises `PonkUnprocessableError` with one sentence, as
        the venue's row in `registry()` states. `body` is the action's own
        body (`{"destination": ...}` on a Solana claim; `new_lower_bin_id`,
        `new_upper_bin_id` and `strategy` on a Solana recenter). Returned as
        the decoded JSON answer of that action. Needs a `trade` key. Takes the
        fund timeout.
        """
        if action not in ("claim", "compound", "rebalance"):
            raise ValueError("action must be 'claim', 'compound' or 'rebalance', got {0!r}".format(action))
        return self._request(
            "POST",
            "/v1/agents/{0}/actions/{1}".format(_seg(agent_id), _seg(action)),
            body=dict(body) if body is not None else None,
            timeout=self.fund_timeout,
        )

    def agent_range_history(self, agent_id: str, range: Optional[str] = None) -> RangeHistory:
        """`GET /v1/agents/{id}/range-history?range=`. The price against the range over time."""
        return RangeHistory.from_dict(
            self._request(
                "GET",
                "/v1/agents/{0}/range-history".format(_seg(agent_id)),
                params={"range": range},
            )
        )

    # -- the legacy shared wallet (0.6.0) ------------------------------------

    def custody_withdraw(self, lamports: Optional[int] = None) -> Withdrawal:
        """`POST /v1/custody/withdraw`. SOL out of the legacy per-user shared wallet.

        Omit `lamports` to sweep what is spendable. The destination is the
        owner's own wallet and cannot be named. Agents with their own wallet
        use `withdraw` or `withdraw_agents`. Needs a `trade` key.
        """
        body: Dict[str, Any] = {}
        if lamports is not None:
            body["lamports"] = lamports
        return Withdrawal.from_dict(
            self._request("POST", "/v1/custody/withdraw", body=body, timeout=self.fund_timeout)
        )

    def custody_exit(self, *, to_sol: Optional[bool] = None) -> Withdrawal:
        """`POST /v1/custody/exit`. Exit every managed agent and sweep every managed wallet home.

        Closes every managed position and sweeps every managed wallet of this
        account, the shared one included, to the owner's own wallet. Needs a
        `trade` key. Takes the fund timeout. `to_sol` as in `exit_agent`.
        """
        return Withdrawal.from_dict(
            self._request(
                "POST",
                "/v1/custody/exit",
                body=_to_sol_body(to_sol),
                timeout=self.fund_timeout,
            )
        )

    # -- account reads (0.6.0) -----------------------------------------------

    def portfolio(self) -> Portfolio:
        """`GET /v1/portfolio`. The account's LP portfolio summary."""
        return Portfolio.from_dict(self._request("GET", "/v1/portfolio"))

    def portfolio_history(self, range: Optional[str] = None) -> PortfolioHistory:
        """`GET /v1/portfolio/history?range=`. `range` is `24h`, `7d`, `30d`, `90d` or `all`."""
        return PortfolioHistory.from_dict(
            self._request("GET", "/v1/portfolio/history", params={"range": range})
        )

    def list_transactions(self, limit: Optional[int] = None) -> List[Transaction]:
        """`GET /v1/transactions?limit=`. Transactions the account's agents sent, newest first."""
        return Transaction.from_list(
            self._request("GET", "/v1/transactions", params={"limit": limit})
        )

    def list_risk_events(self, limit: Optional[int] = None) -> List[RiskEvent]:
        """`GET /v1/risk-events?limit=`. What the risk engine flagged or refused."""
        return RiskEvent.from_list(
            self._request("GET", "/v1/risk-events", params={"limit": limit})
        )

    def list_fees(self, limit: Optional[int] = None) -> List[FeeEvent]:
        """`GET /v1/fees?limit=`. Platform fee events on claimed LP fees, newest first."""
        return FeeEvent.from_list(self._request("GET", "/v1/fees", params={"limit": limit}))

    def fee_summary(self) -> FeeSummary:
        """`GET /v1/fees/summary`. Fee totals for the account."""
        return FeeSummary.from_dict(self._request("GET", "/v1/fees/summary"))

    # -- notifications and recommendations (0.6.0) ---------------------------

    def list_notifications(
        self, status: Optional[str] = None, limit: Optional[int] = None
    ) -> List[Notification]:
        """`GET /v1/notifications?status&limit`. `limit` defaults to 50."""
        return Notification.from_list(
            self._request("GET", "/v1/notifications", params={"status": status, "limit": limit})
        )

    def unread_notifications(self) -> UnreadCount:
        """`GET /v1/notifications/unread-count`."""
        return UnreadCount.from_dict(self._request("GET", "/v1/notifications/unread-count"))

    def mark_all_notifications_read(self) -> ReadAll:
        """`POST /v1/notifications/read-all`. Needs a `trade` key."""
        return ReadAll.from_dict(self._request("POST", "/v1/notifications/read-all"))

    def mark_notification_read(self, notification_id: str) -> None:
        """`POST /v1/notifications/{id}/read`. Needs a `trade` key."""
        self._request("POST", "/v1/notifications/{0}/read".format(_seg(notification_id)))

    def dismiss_notification(self, notification_id: str) -> None:
        """`POST /v1/notifications/{id}/dismiss`. Needs a `trade` key."""
        self._request("POST", "/v1/notifications/{0}/dismiss".format(_seg(notification_id)))

    def list_recommendations(
        self, status: Optional[str] = None, limit: Optional[int] = None
    ) -> List[Recommendation]:
        """`GET /v1/recommendations?status&limit`. `limit` defaults to 50."""
        return Recommendation.from_list(
            self._request("GET", "/v1/recommendations", params={"status": status, "limit": limit})
        )

    def get_recommendation(self, recommendation_id: str) -> Recommendation:
        """`GET /v1/recommendations/{id}`."""
        return Recommendation.from_dict(
            self._request("GET", "/v1/recommendations/{0}".format(_seg(recommendation_id)))
        )

    def review_recommendation(self, recommendation_id: str) -> Recommendation:
        """`POST /v1/recommendations/{id}/review`. Mark it seen. Needs a `trade` key."""
        return self._recommendation_action(recommendation_id, "review")

    def approve_recommendation(self, recommendation_id: str) -> Recommendation:
        """`POST /v1/recommendations/{id}/approve`. Flips the status only.

        No transaction is built or signed by approving. Needs a `trade` key.
        """
        return self._recommendation_action(recommendation_id, "approve")

    def dismiss_recommendation(self, recommendation_id: str) -> Recommendation:
        """`POST /v1/recommendations/{id}/dismiss`. Needs a `trade` key."""
        return self._recommendation_action(recommendation_id, "dismiss")

    def snooze_recommendation(
        self, recommendation_id: str, minutes: Optional[int] = None
    ) -> Recommendation:
        """`POST /v1/recommendations/{id}/snooze`. `minutes` uses the server default when unset."""
        return self._recommendation_action(
            recommendation_id, "snooze", body={"minutes": minutes}
        )

    def _recommendation_action(
        self, recommendation_id: str, action: str, body: Optional[Mapping[str, Any]] = None
    ) -> Recommendation:
        return Recommendation.from_dict(
            self._request(
                "POST",
                "/v1/recommendations/{0}/{1}".format(_seg(recommendation_id), action),
                body=body,
            )
        )

    # -- settings: notifications and saved presets (0.6.0) -------------------

    def notify_settings(self) -> NotifySettings:
        """`GET /v1/notify-settings`. Which Telegram messages the account receives."""
        return NotifySettings.from_dict(self._request("GET", "/v1/notify-settings"))

    def update_notify_settings(
        self,
        *,
        rebalance_telegram: Optional[bool] = None,
        mandate_telegram: Optional[bool] = None,
        weekly_recap_telegram: Optional[bool] = None,
        comments_telegram: Optional[bool] = None,
        copy_alerts: Optional[bool] = None,
    ) -> NotifySettings:
        """`PUT /v1/notify-settings`. Only the switches you pass are changed. Needs a `trade` key.

        `copy_alerts` switches push and Telegram for every action a Copy LP
        follow completes; the notification bell row is written either way.
        """
        body = {
            k: v
            for k, v in (
                ("rebalance_telegram", rebalance_telegram),
                ("mandate_telegram", mandate_telegram),
                ("weekly_recap_telegram", weekly_recap_telegram),
                ("comments_telegram", comments_telegram),
                ("copy_alerts", copy_alerts),
            )
            if v is not None
        }
        return NotifySettings.from_dict(self._request("PUT", "/v1/notify-settings", body=body))

    def list_presets(self) -> List[Preset]:
        """`GET /v1/presets`. The account's saved agent presets."""
        return Preset.from_list(self._request("GET", "/v1/presets"))

    def create_preset(
        self, name: str, overrides: Mapping[str, Any], dex: Optional[str] = None
    ) -> Preset:
        """`POST /v1/presets`. Save a preset (name 1 to 60 characters).

        `overrides` is validated and clamped by the server, and the stored,
        normalized document comes back. `dex` limits it to one venue; `None`
        is any venue except Ponk Clouds, which presets cannot target. Needs a
        `trade` key.
        """
        return Preset.from_dict(
            self._request("POST", "/v1/presets", body=_preset_body(name, overrides, dex))
        )

    def update_preset(
        self, preset_id: str, name: str, overrides: Mapping[str, Any], dex: Optional[str] = None
    ) -> Preset:
        """`PUT /v1/presets/{id}`. Replace a preset in place, keeping its id. Needs a `trade` key."""
        return Preset.from_dict(
            self._request(
                "PUT",
                "/v1/presets/{0}".format(_seg(preset_id)),
                body=_preset_body(name, overrides, dex),
            )
        )

    def delete_preset(self, preset_id: str) -> None:
        """`DELETE /v1/presets/{id}`. Needs a `trade` key."""
        self._request("DELETE", "/v1/presets/{0}".format(_seg(preset_id)))


    # -- swap orders: Jupiter Trigger V2 and Recurring (0.7.0) ---------------
    #
    # Two doors, and neither signs. `plan_orders` validates orders and returns
    # one link on ponk.exchange where the owner's wallet signs them all (the
    # site's own order builders run there). A program that holds its own
    # wallet key uses the self-sign steps instead: `orders_challenge` and
    # `orders_verify` for a Jupiter session, `craft_order_deposit` for an
    # UNSIGNED deposit, `create_price_order` / `create_dca_order` with the
    # signed deposit, `cancel_order` for an UNSIGNED withdrawal and
    # `confirm_order_cancel` to land it.
    #
    # The Jupiter access token is an argument of each call, sent as the
    # X-Jupiter-Session header. This client never keeps it.
    #
    # Every wallet field is the key owner's: the server fills it in and
    # refuses a body that names another wallet. Ponk adds no fee to orders.
    #
    # OUTCOME UNKNOWN. The create and confirm calls land a transaction during
    # the request. A 504 with code `outcome_unknown` (raised as
    # `PonkServerError`) means it may have landed: read `list_orders` before
    # doing anything else, and never retry the same create blindly, or the
    # same order can be funded twice.

    def plan_orders(
        self,
        orders: Optional[Sequence[Mapping[str, Any]]] = None,
        *,
        cancel: Optional[Sequence[Mapping[str, Any]]] = None,
        cancel_all: bool = False,
    ) -> OrderPlan:
        """`POST /v1/orders/plan`. Validate orders and get the one link to sign them.

        `orders` are intents built with `limit_order`, `tp_sl_order` or
        `dca_order` (at most ten per link). `cancel` lists
        `{"family": "price"|"dca", "id": ...}`; `cancel_all=True` cancels every
        open order and active DCA plan, read fresh on the page. Nothing is
        created, signed or sent. A read key is enough: the wallet approves
        every deposit on the page.
        """
        body: Dict[str, Any] = {
            "orders": [dict(o) for o in (orders or [])],
            "cancel": [dict(c) for c in (cancel or [])],
            "cancel_all": bool(cancel_all),
        }
        return OrderPlan.from_dict(self._request("POST", "/v1/orders/plan", body=body))

    def orders_challenge(self, type: str = "message") -> JupiterChallenge:
        """`POST /v1/orders/auth/challenge`. Jupiter's sign-in challenge for the key's wallet.

        `type` is `message` (sign the text) or `transaction` (a memo-only
        transaction that is never sent, for wallets that cannot sign text).
        """
        return JupiterChallenge.from_dict(
            self._request("POST", "/v1/orders/auth/challenge", body={"type": type})
        )

    def orders_verify(
        self, *, signature: Optional[str] = None, signed_transaction: Optional[str] = None
    ) -> JupiterSession:
        """`POST /v1/orders/auth/verify`. Trade the wallet's signature of the challenge
        for a Jupiter session.

        Give `signature` (base58, for a message challenge) or
        `signed_transaction` (base64, for a transaction challenge), not both.
        """
        if (signature is None) == (signed_transaction is None):
            raise ValueError("give signature (message) or signed_transaction (transaction), exactly one")
        body: Dict[str, Any] = (
            {"type": "message", "signature": signature}
            if signature is not None
            else {"type": "transaction", "signedTransaction": signed_transaction}
        )
        return JupiterSession.from_dict(self._request("POST", "/v1/orders/auth/verify", body=body))

    def orders_refresh(self, refresh_token: str) -> JupiterSession:
        """`POST /v1/orders/auth/refresh`. A fresh access token for the session."""
        return JupiterSession.from_dict(
            self._request("POST", "/v1/orders/auth/refresh", body={"refreshToken": refresh_token})
        )

    def orders_logout(self, refresh_token: str) -> Any:
        """`POST /v1/orders/auth/logout`. End the Jupiter session."""
        return self._request("POST", "/v1/orders/auth/logout", body={"refreshToken": refresh_token})

    def order_mint_support(self, mints: Sequence[str]) -> Dict[str, Any]:
        """`GET /v1/orders/mint-support?mints=a,b`. Per mint, `None` when it can be
        used in an order, else the reason Jupiter's deposit would refuse it
        (`"unknown"` when the chain read failed). One to four mints.
        """
        if isinstance(mints, str):
            raise TypeError("mints is a list of mint addresses, not one string")
        return self._request("GET", "/v1/orders/mint-support", params={"mints": ",".join(mints)})

    def craft_order_deposit(
        self,
        jupiter_session: str,
        *,
        input_mint: str,
        output_mint: str,
        amount: str,
        order_type: str,
        order_sub_type: Optional[str] = None,
    ) -> DepositCraft:
        """`POST /v1/orders/deposit/craft`. The UNSIGNED deposit for an order.

        `amount` is base units of `input_mint` (for DCA, per order times the
        count). `order_type` is `price` or `dca`; a price order also takes
        `order_sub_type` `single`, `oco` or `otoco`, which must match the
        create call. The vault is resolved (and registered on first use)
        first. Sign `transaction` with the wallet, then create the order.
        Needs a `trade` key.
        """
        body: Dict[str, Any] = {
            "inputMint": input_mint,
            "outputMint": output_mint,
            "amount": str(amount),
            "orderType": order_type,
        }
        if order_sub_type is not None:
            body["orderSubType"] = order_sub_type
        return DepositCraft.from_dict(
            self._request(
                "POST", "/v1/orders/deposit/craft", body=body, headers=_jupiter(jupiter_session)
            )
        )

    def create_price_order(self, jupiter_session: str, body: Mapping[str, Any]) -> OrderCreated:
        """`POST /v1/orders/price`. Create a limit, trailing, OCO or OTOCO order.

        `body` is Jupiter's create-order body with the signed deposit
        (`depositRequestId`, `depositSignedTx`), for example `orderType`,
        `inputMint`, `outputMint`, `inputAmount`, `triggerMint`, `expiresAt`
        (ms), `triggerCondition` with `triggerPriceUsd` or `trailingBps`,
        `slippageBps`, and `tpPriceUsd` / `slPriceUsd` for a bracket.
        `userPubkey` is filled in by the server. Jupiter lands the deposit
        during this call: on `outcome_unknown` read `list_orders`, never retry
        blindly. Needs a `trade` key. Takes the fund timeout.
        """
        return OrderCreated.from_dict(
            self._request(
                "POST",
                "/v1/orders/price",
                body=dict(body),
                headers=_jupiter(jupiter_session),
                timeout=self.fund_timeout,
            )
        )

    def create_dca_order(self, jupiter_session: str, body: Mapping[str, Any]) -> OrderCreated:
        """`POST /v1/orders/dca`. Create a DCA plan with the signed deposit.

        `body`: `inputMint`, `outputMint`, `inputAmount` (per order times
        `orderCount`), `orderCount`, `intervalSeconds`, `orderType`
        (`time_based`, or `price_conditional` with `triggerMint` and
        `minPriceUsd` and/or `maxPriceUsd`), `depositRequestId`,
        `depositSignedTx`. Same outcome-unknown rule as `create_price_order`.
        Needs a `trade` key. Takes the fund timeout.
        """
        return OrderCreated.from_dict(
            self._request(
                "POST",
                "/v1/orders/dca",
                body=dict(body),
                headers=_jupiter(jupiter_session),
                timeout=self.fund_timeout,
            )
        )

    def cancel_order(self, jupiter_session: str, family: str, order_id: str) -> OrderCancel:
        """`POST /v1/orders/{family}/{id}/cancel`. Stop an order and get its UNSIGNED withdrawal.

        `family` is `price` or `dca`. An expired price order is withdrawn the
        same way. Calling it again on a half-done cancel re-crafts the
        withdrawal. Needs a `trade` key.
        """
        return OrderCancel.from_dict(
            self._request(
                "POST",
                "/v1/orders/{0}/{1}/cancel".format(_family(family), _seg(order_id)),
                headers=_jupiter(jupiter_session),
            )
        )

    def confirm_order_cancel(
        self,
        jupiter_session: str,
        family: str,
        order_id: str,
        *,
        signed_transaction: str,
        cancel_request_id: str,
    ) -> OrderCancel:
        """`POST /v1/orders/{family}/{id}/confirm-cancel`. Land the signed withdrawal.

        The funds return to the owner's wallet. On `outcome_unknown` read
        `list_orders`; the withdrawal may have landed. Needs a `trade` key.
        Takes the fund timeout.
        """
        return OrderCancel.from_dict(
            self._request(
                "POST",
                "/v1/orders/{0}/{1}/confirm-cancel".format(_family(family), _seg(order_id)),
                body={"signedTransaction": signed_transaction, "cancelRequestId": cancel_request_id},
                headers=_jupiter(jupiter_session),
                timeout=self.fund_timeout,
            )
        )

    def list_orders(
        self,
        jupiter_session: str,
        *,
        family: Optional[str] = None,
        state: Optional[str] = None,
        limit: Optional[int] = None,
        offset: Optional[int] = None,
        mint: Optional[str] = None,
    ) -> Dict[str, Any]:
        """`GET /v1/orders`. Open orders (`state="active"`) and history (`"past"`).

        With `family` (`price` or `dca`) the body is Jupiter's history for
        that family (`{"orders": [...]}`); without it, both, as
        `{"price": ..., "dca": ...}`. Jupiter's own shape, returned as is.
        """
        params = {"family": family, "state": state, "limit": limit, "offset": offset, "mint": mint}
        return self._request("GET", "/v1/orders", params=params, headers=_jupiter(jupiter_session))

    def cancel_orders(
        self,
        jupiter_session: str,
        orders: Optional[Sequence[Mapping[str, Any]]] = None,
        *,
        all_orders: bool = False,
    ) -> OrderBatch:
        """`POST /v1/orders/cancel`. Cancel step one for many orders at once.

        `orders` lists `{"family", "id"}` (at most 50), or `all_orders=True`
        cancels every open order, expired price order and active DCA plan,
        read fresh. Each item carries its UNSIGNED withdrawal
        (`item.cancel().transaction`); nothing moves until
        `confirm_order_cancels`. Needs a `trade` key.
        """
        body: Dict[str, Any] = {"orders": [dict(o) for o in (orders or [])], "all": bool(all_orders)}
        if not body["orders"] and not all_orders:
            raise ValueError("name the orders, or pass all_orders=True")
        return OrderBatch.from_dict(
            self._request("POST", "/v1/orders/cancel", body=body, headers=_jupiter(jupiter_session))
        )

    def confirm_order_cancels(
        self, jupiter_session: str, items: Sequence[Mapping[str, Any]]
    ) -> OrderBatch:
        """`POST /v1/orders/confirm-cancel`. Land up to ten signed withdrawals.

        Each item is `{"family", "id", "signedTransaction",
        "cancelRequestId"}`. An item whose answer was lost reports
        `outcome_unknown`, never retried here. Needs a `trade` key. Takes the
        fund timeout.
        """
        return OrderBatch.from_dict(
            self._request(
                "POST",
                "/v1/orders/confirm-cancel",
                body={"items": [dict(i) for i in items]},
                headers=_jupiter(jupiter_session),
                timeout=self.fund_timeout,
            )
        )

    def orders_sign_in(self, sign_message: Callable[[str], str]) -> JupiterSession:
        """Challenge, sign and verify in one call.

        `sign_message` takes Jupiter's challenge text and returns the wallet's
        base58 ed25519 signature of its UTF-8 bytes. Your code signs; this
        client never sees a key. Check the text says it authenticates the
        wallet you expect before signing.
        """
        c = self.orders_challenge("message")
        if not c.challenge:
            raise ValueError("Jupiter sent no challenge text")
        return self.orders_verify(signature=sign_message(c.challenge))

    def place_order(
        self,
        jupiter_session: str,
        family: str,
        body: Mapping[str, Any],
        sign_transaction: Callable[[str], str],
    ) -> OrderCreated:
        """Craft the deposit, have your code sign it, create the order.

        `body` is the create body WITHOUT the deposit fields (see
        `create_price_order` / `create_dca_order`); `inputAmount`,
        `inputMint`, `outputMint` and, for a price order, `orderType` are read
        from it for the craft. `sign_transaction` takes the UNSIGNED base64
        deposit and returns it signed, base64. The crafted amount and mint are
        checked against `body` before your signer is called.
        """
        fam = _family(family)
        sub = body.get("orderType") if fam == "price" else None
        craft = self.craft_order_deposit(
            jupiter_session,
            input_mint=str(body["inputMint"]),
            output_mint=str(body["outputMint"]),
            amount=str(body["inputAmount"]),
            order_type=fam,
            order_sub_type=sub,
        )
        if craft.amount != str(body["inputAmount"]) or craft.mint != str(body["inputMint"]):
            raise ValueError("Jupiter's deposit does not match this order. Nothing was signed.")
        signed = sign_transaction(str(craft.transaction))
        full = dict(body, depositRequestId=craft.request_id, depositSignedTx=signed)
        if fam == "price":
            return self.create_price_order(jupiter_session, full)
        return self.create_dca_order(jupiter_session, full)

    # -- copy, live follow and Copy LP (0.7.0) --------------------------------

    def copy_source(
        self,
        agent_id: str,
        source: str,
        *,
        follow: bool = False,
        auto_follow_pool_moves: bool = False,
    ) -> FollowStatus:
        """`POST /v1/agents/{id}/copy-source`. Record that this agent copies a board agent.

        `source` is the board row's key (`LeaderboardRow` `copy` block). Every
        mirrored setting the create body did not carry is brought over, and
        `follow=True` links it so the leader's config changes follow live.
        Config only, never funds. Needs a `trade` key.
        """
        body = {"source": source, "follow": follow, "auto_follow_pool_moves": auto_follow_pool_moves}
        return FollowStatus.from_dict(
            self._request("POST", "/v1/agents/{0}/copy-source".format(_seg(agent_id)), body=body)
        )

    def follow_status(self, agent_id: str) -> FollowStatus:
        """`GET /v1/agents/{id}/follow`. Whether this copy follows its leader, and what is paused."""
        return FollowStatus.from_dict(self._request("GET", "/v1/agents/{0}/follow".format(_seg(agent_id))))

    def follow_leader(self, agent_id: str, *, auto_follow_pool_moves: bool = False) -> FollowStatus:
        """`POST /v1/agents/{id}/follow`. Follow, live, the agent this copy came from.

        `auto_follow_pool_moves=True` acts on the leader's pool moves and
        exits (through the managed close and self-open, every gate) instead of
        only offering them. Needs a `trade` key.
        """
        return FollowStatus.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/follow".format(_seg(agent_id)),
                body={"auto_follow_pool_moves": auto_follow_pool_moves},
            )
        )

    def update_follow(
        self,
        agent_id: str,
        *,
        auto_follow_pool_moves: Optional[bool] = None,
        resume_keys: Optional[Sequence[str]] = None,
        pause_keys: Optional[Sequence[str]] = None,
    ) -> FollowStatus:
        """`PATCH /v1/agents/{id}/follow`. Change the follow: pool moves, or pause and
        resume mirrored keys. Needs a `trade` key."""
        body: Dict[str, Any] = {}
        if auto_follow_pool_moves is not None:
            body["auto_follow_pool_moves"] = auto_follow_pool_moves
        if resume_keys is not None:
            body["resume_keys"] = list(resume_keys)
        if pause_keys is not None:
            body["pause_keys"] = list(pause_keys)
        return FollowStatus.from_dict(
            self._request("PATCH", "/v1/agents/{0}/follow".format(_seg(agent_id)), body=body)
        )

    def unfollow_leader(self, agent_id: str) -> FollowStatus:
        """`DELETE /v1/agents/{id}/follow`. Stop following; the copy keeps its config. Needs a `trade` key."""
        return FollowStatus.from_dict(self._request("DELETE", "/v1/agents/{0}/follow".format(_seg(agent_id))))

    def answer_follow_offer(self, agent_id: str, accept: bool) -> FollowStatus:
        """`POST /v1/agents/{id}/follow/offer`. Accept or decline the leader's pool move or exit.

        Accept runs the managed close into the agent's own wallet and, for a
        move, the self-open on the new pool, under the mandate and every gate.
        Decline changes nothing. Needs a `trade` key.
        """
        return FollowStatus.from_dict(
            self._request(
                "POST", "/v1/agents/{0}/follow/offer".format(_seg(agent_id)), body={"accept": bool(accept)}
            )
        )

    def list_copy_follows(self) -> CopyFollows:
        """`GET /v1/copy-follows`. Every copy of this account and its follow state."""
        return CopyFollows.from_dict(self._request("GET", "/v1/copy-follows"))

    def follow_leaders(
        self,
        agent_ids: Sequence[str],
        *,
        auto_follow_pool_moves: bool = False,
        unfollow: bool = False,
    ) -> BatchResult:
        """`POST /v1/agents/follow/batch`. Live follow (or `unfollow=True`) for many copies.

        At most 50. Each runs through the single-agent handler; one refusal
        does not stop the others. Needs a `trade` key.
        """
        if isinstance(agent_ids, str):
            raise TypeError("agent_ids is a list of ids, not one string")
        items = [{"agent_id": a, "auto_follow_pool_moves": auto_follow_pool_moves} for a in agent_ids]
        return BatchResult.from_dict(
            self._request("POST", "/v1/agents/follow/batch", body={"items": items, "unfollow": unfollow})
        )

    def follow_many(self, slugs: Sequence[str], *, unfollow: bool = False) -> BatchResult:
        """`POST /v1/follows/batch`. Follow (or unfollow) many shared agents by slug for
        their alerts. Nothing is mirrored or moved. Needs a `trade` key."""
        if isinstance(slugs, str):
            raise TypeError("slugs is a list, not one string")
        return BatchResult.from_dict(
            self._request("POST", "/v1/follows/batch", body={"slugs": list(slugs), "unfollow": unfollow})
        )

    def copy_log(self, agent_id: str) -> CopyLog:
        """`GET /v1/agents/{id}/copy-log`. The Copy LP mirror and what it did or declined."""
        return CopyLog.from_dict(self._request("GET", "/v1/agents/{0}/copy-log".format(_seg(agent_id))))

    def wallet_follow(
        self,
        agent_id: str,
        *,
        leader: Optional[str] = None,
        position: Optional[str] = None,
        size_pct: Optional[float] = None,
        max_usd_per_action: Optional[float] = None,
        pools: Optional[Sequence[str]] = None,
        min_tvl_usd: Optional[float] = None,
        auto_mirror: bool = False,
    ) -> CopyLog:
        """`POST /v1/agents/{id}/wallet-follow`. Mirror a wallet's LP moves with this agent.

        `leader` is required the first time; naming another wallet later
        starts over from its newest action. `size_pct` of the leader's size,
        capped at `max_usd_per_action`; `pools` and `min_tvl_usd` filter;
        `auto_mirror=False` (ask) offers each move, `True` acts on it under
        the mandate. Moves no funds by itself. Needs a `trade` key.
        """
        body: Dict[str, Any] = {"auto_mirror": bool(auto_mirror)}
        for k, v in (
            ("leader", leader),
            ("position", position),
            ("size_pct", size_pct),
            ("max_usd_per_action", max_usd_per_action),
            ("min_tvl_usd", min_tvl_usd),
        ):
            if v is not None:
                body[k] = v
        if pools is not None:
            body["pools"] = list(pools)
        return CopyLog.from_dict(
            self._request("POST", "/v1/agents/{0}/wallet-follow".format(_seg(agent_id)), body=body)
        )

    def unfollow_wallet(self, agent_id: str) -> CopyLog:
        """`DELETE /v1/agents/{id}/wallet-follow`. Stop mirroring. Needs a `trade` key."""
        return CopyLog.from_dict(self._request("DELETE", "/v1/agents/{0}/wallet-follow".format(_seg(agent_id))))

    def answer_wallet_offer(self, agent_id: str, accept: bool) -> CopyLog:
        """`POST /v1/agents/{id}/wallet-follow/offer`. Act on (or decline) a mirrored move
        waiting in ask mode. Needs a `trade` key."""
        return CopyLog.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/wallet-follow/offer".format(_seg(agent_id)),
                body={"accept": bool(accept)},
            )
        )

    def copy_referral(self, key: str) -> CopyReferralOffer:
        """`GET /v1/copy-referral/{key}`. Whether a copied board row offers its owner's referral."""
        return CopyReferralOffer.from_dict(self._request("GET", "/v1/copy-referral/{0}".format(_seg(key))))

    def attach_copy_referral(self, key: str) -> CopyReferralAttach:
        """`POST /v1/copy-referral/{key}`. Attach the copied owner's referral. Needs a `trade` key."""
        return CopyReferralAttach.from_dict(self._request("POST", "/v1/copy-referral/{0}".format(_seg(key))))

    # -- the self-custody loop: prepare, sign in your wallet, mark (0.7.0) ----
    #
    # Every prepare returns UNSIGNED transactions for the key owner's own
    # wallet (the server reads the wallet from the account, never from the
    # body). Sign in wallet software you control, send, then report the
    # signature with the matching mark call, which re-reads the chain before
    # it believes it. Each needs a `trade` key.

    def agent_rebalance_prepare(
        self,
        agent_id: str,
        *,
        new_lower_bin_id: int,
        new_upper_bin_id: int,
        strategy: str,
        max_slippage_bps: int,
        **extra: Any,
    ) -> Prepared:
        """`POST /v1/agents/{id}/rebalance/prepare`. A self-custody agent's rebalance, unsigned."""
        body = dict(
            extra,
            new_lower_bin_id=new_lower_bin_id,
            new_upper_bin_id=new_upper_bin_id,
            strategy=strategy,
            max_slippage_bps=max_slippage_bps,
        )
        return Prepared.from_dict(
            self._request("POST", "/v1/agents/{0}/rebalance/prepare".format(_seg(agent_id)), body=body)
        )

    def agent_rebalance_prepare_split(
        self,
        agent_id: str,
        *,
        new_lower_bin_id: int,
        new_upper_bin_id: int,
        strategy: str,
        max_slippage_bps: int,
        simulate: bool = False,
        **extra: Any,
    ) -> Prepared:
        """`POST /v1/agents/{id}/rebalance/prepare-split`. The close leg of a split rebalance.

        Send it, then build the open leg with `agent_rebalance_prepare_open`
        against a fresh blockhash. `simulate=True` simulates both legs first.
        """
        body = dict(
            extra,
            new_lower_bin_id=new_lower_bin_id,
            new_upper_bin_id=new_upper_bin_id,
            strategy=strategy,
            max_slippage_bps=max_slippage_bps,
        )
        return Prepared.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/rebalance/prepare-split".format(_seg(agent_id)),
                body=body,
                params={"simulate": "true"} if simulate else None,
            )
        )

    def agent_rebalance_prepare_open(self, agent_id: str, body: Mapping[str, Any]) -> Prepared:
        """`POST /v1/agents/{id}/rebalance/prepare-open`. The open leg, after the close confirmed.

        `body`: `close_signature`, `new_lower_bin_id`, `new_upper_bin_id`,
        `strategy`, `max_slippage_bps`, `fee_event_ids`. Sign `open_tx_b64`.
        """
        return Prepared.from_dict(
            self._request(
                "POST", "/v1/agents/{0}/rebalance/prepare-open".format(_seg(agent_id)), body=dict(body)
            )
        )

    def agent_rebalance_mark(
        self,
        agent_id: str,
        *,
        signature: str,
        new_position_address: str,
        close_signature: Optional[str] = None,
    ) -> MarkedTx:
        """`POST /v1/agents/{id}/rebalance/mark-signature`. Report the rebalance your wallet sent."""
        body: Dict[str, Any] = {"signature": signature, "new_position_address": new_position_address}
        if close_signature is not None:
            body["close_signature"] = close_signature
        return MarkedTx.from_dict(
            self._request("POST", "/v1/agents/{0}/rebalance/mark-signature".format(_seg(agent_id)), body=body)
        )

    def agent_fees_prepare(self, agent_id: str) -> Prepared:
        """`POST /v1/agents/{id}/collect-fees/prepare`. The fee claim, unsigned, with the
        platform fee split shown and `draft_event_ids` to mark."""
        return Prepared.from_dict(
            self._request("POST", "/v1/agents/{0}/collect-fees/prepare".format(_seg(agent_id)))
        )

    def agent_fees_mark(self, agent_id: str, *, draft_event_ids: Sequence[str], signature: str) -> MarkedTx:
        """`POST /v1/agents/{id}/collect-fees/mark-signature`. Attach the claim's signature
        to its draft fee events."""
        return MarkedTx.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/collect-fees/mark-signature".format(_seg(agent_id)),
                body={"draft_event_ids": list(draft_event_ids), "signature": signature},
            )
        )

    def agent_fees_confirm(self, agent_id: str, *, signature: str, fee_token_mints: Sequence[str]) -> MarkedTx:
        """`POST /v1/agents/{id}/collect-fees/confirm`. Confirm the fee events once the claim landed."""
        return MarkedTx.from_dict(
            self._request(
                "POST",
                "/v1/agents/{0}/collect-fees/confirm".format(_seg(agent_id)),
                body={"signature": signature, "fee_token_mints": list(fee_token_mints)},
            )
        )

    def position_open_prepare(self, body: Mapping[str, Any]) -> Prepared:
        """`POST /v1/positions/open/prepare`. Open a position from the key's wallet, unsigned.

        `body`: `pool_address`, `dex`, `amount_x`, `amount_y` (base units),
        `lower_bin_id`, `width`, `strategy`, and the route's optional fields.
        """
        return Prepared.from_dict(self._request("POST", "/v1/positions/open/prepare", body=dict(body)))

    def position_mark_tx(
        self,
        *,
        signature: str,
        action_type: str,
        dex: str,
        position_address: Optional[str] = None,
        **extra: Any,
    ) -> MarkedTx:
        """`POST /v1/positions/mark-tx`. Record a transaction your wallet sent (open, claim,
        compound, rebalance, withdraw) so the ledger, PnL and fee events see it.
        Pass `fee_event_ids` and the route's other fields through `extra`."""
        body = dict(extra, signature=signature, action_type=action_type, dex=dex)
        if position_address is not None:
            body["position_address"] = position_address
        return MarkedTx.from_dict(self._request("POST", "/v1/positions/mark-tx", body=body))

    def position_rebalance_split(self, position_address: str, body: Mapping[str, Any]) -> Prepared:
        """`POST /v1/positions/{position}/rebalance/prepare-split`. Close leg of a Meteora rebalance.

        `body`: `new_lower_bin_id`, `new_upper_bin_id`, `strategy`,
        `max_slippage_bps`, and the route's optional fields.
        """
        return Prepared.from_dict(
            self._request(
                "POST",
                "/v1/positions/{0}/rebalance/prepare-split".format(_seg(position_address)),
                body=dict(body),
            )
        )

    def position_rebalance_open(self, position_address: str, body: Mapping[str, Any]) -> Prepared:
        """`POST /v1/positions/{position}/rebalance/prepare-open`. The open leg after the close.

        `body`: `pool_address` plus the reopen fields (`close_signature`,
        `new_lower_bin_id`, `new_upper_bin_id`, `strategy`,
        `max_slippage_bps`, `fee_event_ids`).
        """
        return Prepared.from_dict(
            self._request(
                "POST",
                "/v1/positions/{0}/rebalance/prepare-open".format(_seg(position_address)),
                body=dict(body),
            )
        )

    def position_rebalance_tick(
        self, position_address: str, *, new_lower: int, new_upper: int, max_slippage_bps: int, **extra: Any
    ) -> Prepared:
        """`POST /v1/positions/{position}/rebalance/prepare`. Orca or Raydium recenter, one transaction."""
        body = dict(extra, new_lower=new_lower, new_upper=new_upper, max_slippage_bps=max_slippage_bps)
        return Prepared.from_dict(
            self._request(
                "POST", "/v1/positions/{0}/rebalance/prepare".format(_seg(position_address)), body=body
            )
        )

    def position_compound_prepare(self, position_address: str) -> Prepared:
        """`POST /v1/positions/{position}/compound/prepare`. Claim and re-deposit, unsigned.

        Meteora DLMM, Meteora DAMM v2, Orca and Raydium."""
        return Prepared.from_dict(
            self._request("POST", "/v1/positions/{0}/compound/prepare".format(_seg(position_address)))
        )

    def position_claim_prepare(self, position_address: str) -> Prepared:
        """`POST /v1/positions/{position}/claim-fees/prepare`. Claim fees, unsigned.

        A Meteora DAMM v2 position on the key's wallet claims here too (sync
        it first with `positions_sync` if ponk has not seen it); without a key,
        use `damm_v2_claim_prepare`."""
        return Prepared.from_dict(
            self._request("POST", "/v1/positions/{0}/claim-fees/prepare".format(_seg(position_address)))
        )

    def lp_withdraw_prepare(
        self, dex: str, *, pool_address: str, position: str, bps_to_remove: int
    ) -> Prepared:
        """`POST /v1/lp/{dex}/withdraw/prepare`. Withdraw from your own position, unsigned.

        `dex` is `meteora_dlmm`, `meteora_damm_v2`, `orca`, `raydium` or
        `ponk_clouds` (Ponk Clouds is closed to new liquidity and a held
        position can always be withdrawn). `bps_to_remove` 1 to 10000; 10000
        removes everything and closes the position. The owner is the key's
        wallet. On `meteora_damm_v2` the closing 100% claims the fees first
        (and so carries Ponk's fee on them), a partial withdraw collects no
        fees, and `closes_position` on the result says whether the position
        is also closed: one holding vested or locked liquidity, or on a pool
        with a farming reward, cannot be, though its liquidity and fees still
        come out.
        """
        body = {"pool_address": pool_address, "position": position, "bps_to_remove": int(bps_to_remove)}
        return Prepared.from_dict(
            self._request("POST", "/v1/lp/{0}/withdraw/prepare".format(_seg(dex)), body=body)
        )

    # -- self-custody builders for any wallet, no key needed ------------------
    #
    # The `/public/lp/{dex}/...` routes build an UNSIGNED transaction for the
    # `owner` you name, simulated before it is returned. Nothing is signed or
    # sent: sign it in wallet software you control. Echo any `fee_event_ids`
    # to `position_mark_tx` with the signature once it lands.

    def lp_withdraw_prepare_public(
        self, dex: str, *, pool_address: str, position: str, owner: str, bps_to_remove: int
    ) -> Prepared:
        """`POST /public/lp/{dex}/withdraw/prepare`. Withdraw from `owner`'s position, unsigned.

        `dex` is `meteora_damm_v2`, `orca`, `raydium` or `ponk_clouds`
        (Meteora DLMM withdraws through `lp_withdraw_prepare` with a key).
        `bps_to_remove` 1 to 10000. The position must be `owner`'s and sit
        on `pool_address`, or the server refuses before building.
        """
        body = {
            "pool_address": pool_address,
            "position": position,
            "owner": owner,
            "bps_to_remove": int(bps_to_remove),
        }
        return Prepared.from_dict(
            self._request("POST", "/public/lp/{0}/withdraw/prepare".format(_seg(dex)), body=body)
        )

    def lp_add_liquidity_prepare(
        self,
        dex: str,
        *,
        pool_address: str,
        position: str,
        owner: str,
        amount_x: Union[int, str],
        amount_y: Union[int, str],
    ) -> Prepared:
        """`POST /public/lp/{dex}/add-liquidity/prepare`. Add to an existing position, unsigned.

        `dex` is `meteora_damm_v2`, `orca` or `raydium`. `amount_x` and
        `amount_y` are base units; they are sent as strings so a u64 survives
        JSON. On `meteora_damm_v2` the pool's curve takes them in its own
        ratio, so they are ceilings.
        """
        body = {
            "pool_address": pool_address,
            "position": position,
            "owner": owner,
            "amount_x": str(amount_x),
            "amount_y": str(amount_y),
        }
        return Prepared.from_dict(
            self._request("POST", "/public/lp/{0}/add-liquidity/prepare".format(_seg(dex)), body=body)
        )

    def damm_v2_open_prepare(
        self,
        *,
        pool_address: str,
        owner: str,
        amount_x: Union[int, str],
        amount_y: Union[int, str],
        max_slippage_bps: Optional[int] = None,
    ) -> Prepared:
        """`POST /public/lp/meteora_damm_v2/open/prepare`. Open a Meteora DAMM v2 position, unsigned.

        A DAMM v2 position is a share of the pool with NO price range, so it
        opens with two amounts and nothing else. `amount_x` and `amount_y` are
        base units (sent as strings), ceilings the pool's curve takes in its
        own ratio; both zero is refused. `max_slippage_bps` defaults to 100
        on the server and is clamped to 1..1000. The transaction is already
        partially signed by the fresh position-NFT mint it creates;
        `position_address` and `position_nft_mint` on the result name the
        new position. Whoever holds the NFT owns the position.
        """
        body: Dict[str, Any] = {
            "pool_address": pool_address,
            "owner": owner,
            "amount_x": str(amount_x),
            "amount_y": str(amount_y),
        }
        if max_slippage_bps is not None:
            body["max_slippage_bps"] = int(max_slippage_bps)
        return Prepared.from_dict(
            self._request("POST", "/public/lp/meteora_damm_v2/open/prepare", body=body)
        )

    def damm_v2_claim_prepare(self, *, pool_address: str, position: str, owner: str) -> Prepared:
        """`POST /public/lp/meteora_damm_v2/claim/prepare`. Claim a DAMM v2 position's fees, unsigned.

        Ponk's fee on the claimed fees is in the same transaction; `fee` on
        the result is the per-leg review and `fee_event_ids` the drafts to
        echo to `position_mark_tx` with the signature. A position with nothing
        to claim raises `PonkBadRequestError`.
        """
        body = {"pool_address": pool_address, "position": position, "owner": owner}
        return Prepared.from_dict(
            self._request("POST", "/public/lp/meteora_damm_v2/claim/prepare", body=body)
        )

    def reclaim_wsol_prepare(self) -> Prepared:
        """`POST /v1/wallet/reclaim-wsol/prepare`. Unwrap the wallet's wSOL and reclaim its rent."""
        return Prepared.from_dict(self._request("POST", "/v1/wallet/reclaim-wsol/prepare"))

    def stranded_positions(self) -> StrandedPositions:
        """`GET /v1/wallet/stranded-positions`. Empty positions still holding rent."""
        return StrandedPositions.from_dict(self._request("GET", "/v1/wallet/stranded-positions"))

    def cleanup_position_prepare(self, position_address: str) -> Prepared:
        """`POST /v1/wallet/cleanup-position/prepare`. Close a stranded position, unsigned."""
        return Prepared.from_dict(
            self._request(
                "POST", "/v1/wallet/cleanup-position/prepare", body={"position_address": position_address}
            )
        )

    def positions_sync(
        self,
        *,
        pool_address: Optional[str] = None,
        position_address: Optional[str] = None,
        dex: Optional[str] = None,
    ) -> List[Position]:
        """`POST /v1/positions/sync`. Re-read the wallet's positions from chain. Needs a `trade` key."""
        body = {
            k: v
            for k, v in (("pool_address", pool_address), ("position_address", position_address), ("dex", dex))
            if v is not None
        }
        return Position.from_list(self._request("POST", "/v1/positions/sync", body=body))

    def share_position_telegram(self, card: Mapping[str, Any]) -> TelegramShared:
        """`POST /v1/positions/share-telegram`. Post a PnL card to your linked Telegram.

        `card`: `win`, `fee_pct`, and the optional figures (`pnl_usd`,
        `pnl_pct`, `fees_usd`, `il_usd`, `capital_usd`, `bin_step`,
        `held_d`, `held_h`, `held_m`, `referral_code`). Linking Telegram
        itself is done in the app. Needs a `trade` key.
        """
        return TelegramShared.from_dict(self._request("POST", "/v1/positions/share-telegram", body=dict(card)))

    def clouds_referrals(self) -> Dict[str, Any]:
        """`GET /v1/clouds/referrals`. Your Ponk Clouds referral accruals, read from chain."""
        return self._request("GET", "/v1/clouds/referrals")

    def clouds_referral_claim_prepare(self, pool: str) -> Prepared:
        """`POST /v1/clouds/referrals/claim/prepare`. Claim one pool's referral accrual, unsigned."""
        return Prepared.from_dict(
            self._request("POST", "/v1/clouds/referrals/claim/prepare", body={"pool": pool})
        )

    # -- account: calls, push, cards, referral, privacy, logs (0.7.0) --------

    def call_preview(self, mint: str) -> CallPreview:
        """`GET /v1/calls/preview?mint=`. What a call on this token would attach.

        `mint` is a Solana mint, an EVM token id (`eip155:<chain id>:0x...`)
        or an EVM pool id; a pool resolves to its token (the side that is not
        the gas coin or a stable) and the answer's `mint` is that token's id.
        The answer carries `chain` and, on an EVM token, `price_source`.
        """
        return CallPreview.from_dict(self._request("GET", "/v1/calls/preview", params={"mint": mint}))

    def post_call(self, mint: str, text: str) -> Call:
        """`POST /v1/calls`. Post a Ponk Call on any token. The server reads your
        position from chain: holding it earns the call the Holder mark, and no
        position is needed to call. One call per token every 6 hours. Needs a
        `trade` key.

        `mint` takes the same three forms as `call_preview`: a Solana mint,
        an EVM token id or an EVM pool id (the pool's token is called). A call
        on an EVM token is posted by hand (`auto` is false), and its Holder
        mark is your own EVM agents whose pool holds the token. A gas coin or
        a dollar stable is refused (`PonkBadRequestError`)."""
        return Call.from_dict(self._request("POST", "/v1/calls", body={"mint": mint, "text": text}))

    def delete_call(self, call_id: str) -> Any:
        """`DELETE /v1/calls/{id}`. Delete your own call. Needs a `trade` key."""
        return self._request("DELETE", "/v1/calls/{0}".format(_seg(call_id)))

    def push_settings(self, endpoint: Optional[str] = None) -> PushSettings:
        """`GET /v1/push?endpoint=`. Web Push switches and how many devices are subscribed."""
        return PushSettings.from_dict(self._request("GET", "/v1/push", params={"endpoint": endpoint}))

    def set_push_prefs(self, prefs: Mapping[str, Any]) -> Dict[str, Any]:
        """`PUT /v1/push/prefs`. Switch push kinds on or off; only the keys passed change.
        Needs a `trade` key."""
        return self._request("PUT", "/v1/push/prefs", body=dict(prefs))

    def push_subscribe(self, endpoint: str, *, p256dh: str, auth: str) -> None:
        """`POST /v1/push/subscriptions`. Register a browser push subscription (only a
        browser push service's endpoint is accepted). Needs a `trade` key."""
        self._request(
            "POST", "/v1/push/subscriptions", body={"endpoint": endpoint, "keys": {"p256dh": p256dh, "auth": auth}}
        )

    def push_unsubscribe(self, endpoint: str) -> None:
        """`DELETE /v1/push/subscriptions`. Remove one subscription. Needs a `trade` key."""
        self._request("DELETE", "/v1/push/subscriptions", body={"endpoint": endpoint})

    def push_test(self) -> PushTest:
        """`POST /v1/push/test`. Send a test push to every device (once a minute). Needs a `trade` key."""
        return PushTest.from_dict(self._request("POST", "/v1/push/test"))

    def pnl_card(self) -> CardLook:
        """`GET /v1/pnl-card`. The PnL share card's saved look."""
        return CardLook.from_dict(self._request("GET", "/v1/pnl-card"))

    def set_pnl_card(self, prefs: Mapping[str, Any]) -> CardLook:
        """`PUT /v1/pnl-card`. Save the PnL card look (`background`, `fields`, `units`,
        `identity`, `custom_name`, `avatar`, `show_referral`, `show_qr`, `accent`).
        Needs a `trade` key."""
        return CardLook.from_dict(self._request("PUT", "/v1/pnl-card", body=dict(prefs)))

    def referral_card(self) -> CardLook:
        """`GET /v1/referral-card`. The referral card's saved look."""
        return CardLook.from_dict(self._request("GET", "/v1/referral-card"))

    def set_referral_card(self, prefs: Mapping[str, Any]) -> CardLook:
        """`PUT /v1/referral-card`. Save the referral card look. Needs a `trade` key."""
        return CardLook.from_dict(self._request("PUT", "/v1/referral-card", body=dict(prefs)))

    def set_referral_code(self, code: str) -> Referral:
        """`POST /v1/referral/code`. Claim the referral code this account was referred by.
        Needs a `trade` key."""
        return Referral.from_dict(self._request("POST", "/v1/referral/code", body={"code": code}))

    def add_referral_code(self, code: str, label: Optional[str] = None) -> Referral:
        """`POST /v1/referral/codes`. Add one of your own referral codes. Needs a `trade` key."""
        return Referral.from_dict(
            self._request("POST", "/v1/referral/codes", body={"code": code, "label": label})
        )

    def apply_creator(self, *, handle: Optional[str] = None, note: Optional[str] = None) -> Referral:
        """`POST /v1/referral/creator/apply`. Apply for the Creator tier. Needs a `trade` key."""
        return Referral.from_dict(
            self._request("POST", "/v1/referral/creator/apply", body={"handle": handle, "note": note})
        )

    def privacy(self) -> Privacy:
        """`GET /v1/me/privacy`. Since 2026-10-29 every Ponk account is
        public, so this answers the public state. Kept for older code."""
        return Privacy.from_dict(self._request("GET", "/v1/me/privacy"))

    def set_privacy(
        self,
        *,
        is_public: bool,
        show_wallet: bool = False,
        show_usd: bool = True,
        share_swaps: bool = False,
        rank_anon: bool = True,
    ) -> Privacy:
        """`PUT /v1/me/privacy`. Every account is public since 2026-10-29: the
        server accepts this body, ignores it and answers the public state. Kept
        so older code does not break. Needs a `trade` key."""
        body = {
            "is_public": bool(is_public),
            "show_wallet": bool(show_wallet),
            "show_usd": bool(show_usd),
            "share_swaps": bool(share_swaps),
            "rank_anon": bool(rank_anon),
        }
        return Privacy.from_dict(self._request("PUT", "/v1/me/privacy", body=body))

    def answer_privacy_prompt(self, keep_public: bool) -> Privacy:
        """`POST /v1/me/privacy/ack`. The prompt it answered no longer exists;
        the server accepts and ignores it and answers the public state. Needs a
        `trade` key."""
        return Privacy.from_dict(
            self._request("POST", "/v1/me/privacy/ack", body={"keep_public": bool(keep_public)})
        )

    def leaderboard_privacy(self) -> LeaderboardPrivacy:
        """`GET /v1/leaderboard-privacy`. How your agents appear on the public board."""
        return LeaderboardPrivacy.from_dict(self._request("GET", "/v1/leaderboard-privacy"))

    def set_leaderboard_privacy(
        self, *, visible: bool, show_name: bool, show_wallet: bool, display_name: Optional[str] = None
    ) -> LeaderboardPrivacy:
        """`PUT /v1/leaderboard-privacy`. Needs a `trade` key."""
        body = {"visible": visible, "show_name": show_name, "show_wallet": show_wallet, "display_name": display_name}
        return LeaderboardPrivacy.from_dict(self._request("PUT", "/v1/leaderboard-privacy", body=body))

    def agent_visibility(self, agent_id: str) -> AgentVisibility:
        """`GET /v1/agents/{id}/leaderboard-visibility`."""
        return AgentVisibility.from_dict(
            self._request("GET", "/v1/agents/{0}/leaderboard-visibility".format(_seg(agent_id)))
        )

    def set_agent_visibility(self, agent_id: str, hidden: bool) -> AgentVisibility:
        """`PUT /v1/agents/{id}/leaderboard-visibility`. Keep one agent off the board. Needs a `trade` key."""
        return AgentVisibility.from_dict(
            self._request(
                "PUT", "/v1/agents/{0}/leaderboard-visibility".format(_seg(agent_id)), body={"hidden": bool(hidden)}
            )
        )

    def clear_logs(self) -> LogsCleared:
        """`DELETE /v1/logs`. Hide the activity log up to now. The fund ledger is never
        deleted. Needs a `trade` key."""
        return LogsCleared.from_dict(self._request("DELETE", "/v1/logs"))

    def weekly_recap(self) -> WeeklyRecap:
        """`GET /v1/recap/weekly`. The weekly recap card's figures: the week's
        agents, summed P&L and fees, the best agent (with its `chain`) and
        your rank in the week's race across every chain. Returns
        `WeeklyRecap` (0.16.0; earlier versions returned the decoded body)."""
        return WeeklyRecap.from_dict(self._request("GET", "/v1/recap/weekly"))

    def feed_prefs(self) -> FeedPrefs:
        """`GET /v1/feed-prefs`. The account's saved chain filter.

        One choice per account, used by every signed-in board and tracker read
        that names no `chains`. `chains` lists the chain ids it covers and
        `all` is true when that is every chain. A `read` key is enough.
        """
        return FeedPrefs.from_dict(self._request("GET", "/v1/feed-prefs"))

    def set_feed_prefs(self, chains: Union[str, Sequence[str], None]) -> FeedPrefs:
        """`PATCH /v1/feed-prefs`. Save the account's chain filter.

        `chains` is a list of chain ids (`["solana", "bsc"]`) or `"all"`;
        `None` or an empty list is every chain. `bnb` is sent as `bsc`; an id
        outside `ponk.evm.CHAINS` raises `ValueError` before a request. Needs
        a `trade` key.
        """
        if chains is None or (not isinstance(chains, str) and len(chains) == 0):
            body_chains: Any = "all"
        elif isinstance(chains, str) and chains.strip().lower() == "all":
            body_chains = "all"
        else:
            body_chains = _chain_ids(chains)
        return FeedPrefs.from_dict(
            self._request("PATCH", "/v1/feed-prefs", body={"chains": body_chains})
        )

    def my_ponkillionaires(self) -> Dict[str, Any]:
        """`GET /v1/ponkillionaires`. Your standing in this week's race."""
        return self._request("GET", "/v1/ponkillionaires")

    def telegram_status(self) -> TelegramStatus:
        """`GET /v1/telegram`. Whether Telegram is linked. Linking is done in the app."""
        return TelegramStatus.from_dict(self._request("GET", "/v1/telegram"))

    # -- rank presets (0.7.0) ----------------------------------------------------

    def rank_presets(
        self,
        dex: str,
        pool: str,
        *,
        window_days: Optional[int] = None,
        capital_usd: Optional[float] = None,
        include_mine: Optional[bool] = None,
    ) -> PresetRank:
        """`POST /v1/presets/rank`. Every wizard preset, and your saved models, replayed on
        one pool's window by the site's Plot engine and ranked by net result.

        `dex` is `meteora_dlmm`, `orca` or `raydium`; `window_days` 7, 14, 30
        or 90. A pure simulation: nothing moves. Six ranks a minute per
        account (429 `PonkRateLimitedError` past that); a repeat for the same
        pool and window is cached.
        """
        body = {
            "dex": dex,
            "pool": pool,
            "window_days": window_days,
            "capital_usd": capital_usd,
            "include_mine": include_mine,
        }
        return PresetRank.from_dict(self._request("POST", "/v1/presets/rank", body=body))

    # -- 0.22.0: the Ponkfolio wallet data plane (public, no key) -----------
    #
    # The routes the Ponkfolio wallet itself reads: its networks, balances on
    # every chain, swap quotes (Ponk's own router, or LI.FI for cross-chain,
    # Bitcoin and the networks Ponk's router does not serve), UNSIGNED swap
    # transactions and the state of a LI.FI transfer. They live under `/dex`
    # on the same base URL, answer `{"data": ...}`, and are public: this
    # client sends them no API key and no session, whichever it holds.
    #
    # THIS CLIENT NEVER SIGNS OR BROADCASTS. `prepare_swap` returns
    # transactions for the caller's own wallet to sign and send.

    def _dex(self, method: str, path: str, **kwargs: Any) -> Any:
        """One call to the wallet data plane: no credential, `data` unwrapped."""
        payload = self._request(method, "/dex" + path, no_auth=True, **kwargs)
        if isinstance(payload, Mapping) and "data" in payload:
            return payload["data"]
        raise PonkError(
            "{0} /dex{1} answered without its data envelope: {2!r}".format(method, path, payload)
        )

    def wallet_networks(self) -> List[WalletNetwork]:
        """`GET /dex/networks`. Every network the Ponkfolio wallet holds, with
        the `chain` id the other wallet calls take, its gas coin, explorer, and
        whether Ponk reads balances, quotes a same-chain swap (`router` `ponk`
        or `lifi`) and bridges there. Static, the cheap first call. No key.
        """
        return WalletNetwork.from_list(self._dex("GET", "/networks"))

    def wallet_portfolio(
        self, wallets: Sequence[Union[str, Sequence[str]]]
    ) -> WalletPortfolio:
        """`GET /dex/portfolio?wallets=chain:addr,...`. Balances of up to 40
        wallets across chains, priced in USD. No key.

        Each entry is a `"chain:address"` string or a `(chain, address)` pair.
        `chain` is `solana`, `bitcoin` (one address per entry, any mainnet
        address shape) or an EVM network by id, alias or EIP-155 number
        (`wallet_networks()` lists them); one EVM address can be read on many
        networks by naming each. A chain Ponk does not read comes back as an
        `unsupported` entry in `chains`, never as an error for the whole
        request; a malformed entry or address answers 400.

        `total_usd` and each `usd_value` are `None` when they could not be
        priced: unknown, never zero. Rate limited per client (429
        `PonkRateLimitedError`).
        """
        entries = _wallet_entries(wallets)
        return WalletPortfolio.from_dict(
            self._dex("GET", "/portfolio", params={"wallets": ",".join(entries)})
        )

    def swap_quote(
        self,
        chain: str,
        token_in: str,
        token_out: str,
        amount_in: Union[str, int],
        *,
        slippage_bps: Optional[int] = None,
        to_chain: Optional[str] = None,
        wallet: Optional[str] = None,
        to_address: Optional[str] = None,
    ) -> SwapQuote:
        """`GET /dex/quote`. Price a swap and store the quote. No key.

        `amount_in` is BASE UNITS of `token_in` (an int or a digit string);
        tokens are addresses (mints on Solana), `native` for a chain's gas
        coin. `slippage_bps` is 0 to 10000 (server default 50).

        Without `to_chain`, a swap on Solana, Ethereum, Base or Arbitrum is
        quoted by Ponk's own router. With `to_chain` (any pair but Solana to
        Solana), or on any other network, it is LI.FI's: `engine` is `lifi`.
        `wallet` (the paying address) lets a LI.FI quote carry that wallet's
        own transaction, so `prepare_swap` signs exactly what was reviewed,
        and is required to quote from Bitcoin. `to_address` is the receiving
        address on `to_chain` when it is another kind of chain (an EVM
        address for Solana to Ethereum, a bc1 address for Bitcoin).

        Errors: 404 `token_not_found`, 422 `no_route` or
        `token_not_tradable`, 503 `upstream_busy` (retry in seconds), 502
        `upstream_error`.
        """
        if isinstance(amount_in, bool) or not str(amount_in).isdigit():
            raise ValueError(
                "amount_in is base units of token_in, a positive integer. Nothing was sent."
            )
        params = {
            "chain": chain,
            "tokenIn": token_in,
            "tokenOut": token_out,
            "amountIn": str(amount_in),
            "slippageBps": slippage_bps,
            "toChain": to_chain,
            "wallet": wallet,
            "toAddress": to_address,
        }
        return SwapQuote.from_dict(self._dex("GET", "/quote", params=params))

    def prepare_swap(
        self,
        quote_id: str,
        wallet: str,
        *,
        route_index: Optional[int] = None,
        priority: Optional[str] = None,
        unlimited_approval: Optional[bool] = None,
        impact_acknowledged: Optional[bool] = None,
        to_address: Optional[str] = None,
    ) -> PreparedSwap:
        """`POST /dex/swap/prepare`. The UNSIGNED transaction(s) for a quote.
        No key.

        Ponk never signs or broadcasts: the caller's own wallet signs what
        comes back and sends it. `PreparedSwap.kind` is `solana`
        (`transaction_base64`), `evm` (`steps`, an approval first when one is
        needed, sent in order) or `bitcoin` (`psbt_hex`, `to`, `value_sats`).

        Every predictable failure is refused before anything is handed back:
        422 `risk_rejected` (the error body's `details` carries the checks and
        a `simulation` with its typed `reason`), 410 `quote_expired` (quote
        again), 409 `price_moved` (a LI.FI quote taken without the wallet
        re-quoted below the reviewed minimum; quote again), 404
        `quote_not_found`.

        `route_index` picks a route other than the best; `priority` is `low`,
        `normal` or `high`; `unlimited_approval` and `impact_acknowledged`
        apply to Ponk's own router; `to_address` is the receiving address of a
        LI.FI swap to another kind of chain. Read a LI.FI swap afterwards with
        `swap_status(quote_id, tx_hash)`.
        """
        if not quote_id or not wallet:
            raise ValueError("quote_id and wallet are required. Nothing was sent.")
        if priority is not None and priority not in ("low", "normal", "high"):
            raise ValueError("priority is low, normal or high. Nothing was sent.")
        body = _drop_none(
            {
                "quoteId": quote_id,
                "wallet": wallet,
                "routeIndex": route_index,
                "priority": priority,
                "unlimitedApproval": unlimited_approval,
                "impactAcknowledged": impact_acknowledged,
                "toAddress": to_address,
            }
        )
        return PreparedSwap.from_dict(self._dex("POST", "/swap/prepare", body=body))

    def swap_status(self, quote_id: str, tx_hash: str) -> SwapStatus:
        """`GET /dex/swap/status?quoteId&hash`. Where a LI.FI swap is. No key.

        `tx_hash` is the source transaction the wallet sent. `state` is
        `pending`, `done`, `partial`, `refunded` or `failed`; anything LI.FI
        cannot say (not seen yet, unreachable) is `pending`, which never means
        the funds are lost. A quote of Ponk's own router answers 404
        `quote_not_found`: its swap lands in one transaction on its chain.
        """
        if not quote_id or not tx_hash:
            raise ValueError("quote_id and tx_hash are required. Nothing was sent.")
        return SwapStatus.from_dict(
            self._dex("GET", "/swap/status", params={"quoteId": quote_id, "hash": tx_hash})
        )

    # -- 0.22.0: the Payments agent (Ponkfolio agentic commerce) -------------
    #
    # The Payments agent has its own Solana and Base wallets, funded by the
    # owner in USDC, and pays inside limits the owner signed with their own
    # wallet: a cap per payment, a monthly budget, a payee list and an expiry.
    # The limits are enforced by Ponk's server. A key can read the agent, pay
    # and read payments; approving, declining, setting limits and withdrawing
    # need the owner's wallet signature in the Ponkfolio app and are not part
    # of this client.

    def payments_agent(self) -> Optional[PayAgent]:
        """`GET /v1/pay/agent`. The account's Payments agent: its wallets,
        balances, signed limits, this month's spending and the payments
        waiting for the owner. `None` when the account has none (it is created
        in the Ponkfolio app). A `read` key is enough.
        """
        payload = self._request("GET", "/v1/pay/agent")
        agent = payload.get("agent") if isinstance(payload, Mapping) else None
        return None if agent is None else PayAgent.from_dict(agent)

    def pay(
        self,
        *,
        confirm: bool,
        url: Optional[str] = None,
        method: Optional[str] = None,
        body: Optional[str] = None,
        to: Optional[str] = None,
        amount_usd: Optional[float] = None,
        chain: Optional[str] = None,
        label: Optional[str] = None,
        idempotency_key: Optional[str] = None,
    ) -> PayResult:
        """`POST /v1/pay`. Pay in USDC from the Payments agent. MOVES REAL MONEY.

        `confirm` must be exactly `True`, or `ValueError` and nothing is sent:
        a payment inside the owner's limits is sent at once and cannot be
        reversed.

        Either `url`, an x402 resource (https only; `method` `GET` or `POST`,
        `body` the POST body as text): Ponk requests it, pays what its 402
        answer asks on Base or Solana, and returns what it answered. Or `to`
        with `amount_usd` (USDC): a payment to that address; `chain` is
        `solana` or `base`, read from the address when left out. `label` names
        the payee or purpose for the owner. `idempotency_key` (1 to 128
        characters) makes a retry answer the first payment instead of paying
        twice: set one.

        The answer's `status`: `paid`; `pending_approval` (nothing was paid,
        the owner approves or declines it in the Ponkfolio app: read it again
        with `get_payment(id)` and never resend it under a new idempotency
        key); `refused` (nothing was paid, `reason` says why); `failed`; or
        `unknown` (sent, not confirmed: read it with `get_payment(id)` before
        anything else). Needs a `trade` key. Takes the fund timeout.
        """
        _confirmed(confirm, "pay. A payment inside the owner's limits is sent at once and cannot be reversed")
        if url is not None:
            if to is not None or amount_usd is not None or chain is not None:
                raise ValueError("give either url (x402) or to with amount_usd, not both. Nothing was sent.")
            if not url.startswith("https://"):
                raise ValueError("an x402 url must be https. Nothing was sent.")
            if method is not None and method.upper() not in ("GET", "POST"):
                raise ValueError("method is GET or POST. Nothing was sent.")
            payload: Dict[str, Any] = {
                "url": url,
                "method": method.upper() if method is not None else None,
                "body": body,
            }
        else:
            if to is None or amount_usd is None:
                raise ValueError("give url (an x402 resource), or to with amount_usd. Nothing was sent.")
            if method is not None or body is not None:
                raise ValueError("method and body go with url only. Nothing was sent.")
            if isinstance(amount_usd, bool) or not amount_usd > 0:
                raise ValueError("amount_usd must be above 0. Nothing was sent.")
            inferred = _pay_chain_of(to)
            if inferred is None or (chain is not None and chain != inferred):
                raise ValueError(
                    "{0} is not a {1} address. Nothing was sent.".format(to, chain or "Solana or Base")
                )
            payload = {"to": to, "chain": inferred, "amountUsd": amount_usd}
        if idempotency_key is not None and not 1 <= len(idempotency_key) <= 128:
            raise ValueError("idempotency_key is 1 to 128 characters. Nothing was sent.")
        payload["label"] = label
        payload["idempotencyKey"] = idempotency_key
        return PayResult.from_dict(
            self._request("POST", "/v1/pay", body=_drop_none(payload), timeout=self.fund_timeout)
        )

    def list_payments(self, status: Optional[str] = None, limit: int = 50) -> List[Payment]:
        """`GET /v1/pay/requests?status&limit`. The Payments agent's Activity
        log, newest first: every payment and refusal with its reason.
        `status` filters (`pending_approval`, `paying`, `paid`, `refused`,
        `declined`, `failed`, `unknown`, `expired`). A `read` key is enough.
        """
        payload = self._request("GET", "/v1/pay/requests", params={"status": status, "limit": limit})
        items = payload.get("items") if isinstance(payload, Mapping) else None
        return Payment.from_list(items or [])

    def get_payment(self, payment_id: str) -> Payment:
        """`GET /v1/pay/requests/{id}`. One payment as it is now: after a
        `pending_approval`, whether the owner approved it (then `paid`, with
        the transaction) or declined it, and after an `unknown`, how it
        ended. A `read` key is enough.
        """
        return Payment.from_dict(
            self._request("GET", "/v1/pay/requests/{0}".format(_seg(payment_id)))
        )


_SOLANA_ADDRESS = re.compile(r"^[1-9A-HJ-NP-Za-km-z]{32,44}$")
_EVM_ADDRESS = re.compile(r"^0x[0-9a-fA-F]{40}$")

#: Most `chain:address` entries one portfolio read may name.
MAX_PORTFOLIO_WALLETS = 40


def _pay_chain_of(address: str) -> Optional[str]:
    """`base` for a 0x address, `solana` for a base58 one, else `None`."""
    if _EVM_ADDRESS.match(address or ""):
        return "base"
    if _SOLANA_ADDRESS.match(address or ""):
        return "solana"
    return None


def _wallet_entries(wallets: Sequence[Union[str, Sequence[str]]]) -> List[str]:
    """`chain:address` strings from strings or (chain, address) pairs."""
    if isinstance(wallets, str):
        raise TypeError("wallets is a list of 'chain:address' entries, not one string")
    out: List[str] = []
    for w in wallets:
        if isinstance(w, str):
            chain, sep, address = w.partition(":")
        else:
            pair = list(w)
            if len(pair) != 2:
                raise ValueError("a wallet pair is (chain, address), got {0!r}".format(w))
            chain, sep, address = str(pair[0]), ":", str(pair[1])
        chain, address = chain.strip(), address.strip()
        if not sep or not chain or not address or "," in address or "," in chain:
            raise ValueError(
                "invalid wallet entry {0!r}, expected chain:address. Nothing was sent.".format(w)
            )
        out.append("{0}:{1}".format(chain, address))
    if not out:
        raise ValueError("wallets must name at least one chain:address. Nothing was sent.")
    if len(out) > MAX_PORTFOLIO_WALLETS:
        raise ValueError(
            "at most {0} wallet entries per request. Nothing was sent.".format(MAX_PORTFOLIO_WALLETS)
        )
    return out


def _jupiter(token: str) -> Dict[str, str]:
    """The X-Jupiter-Session header for one call. The token is not kept."""
    if not token or not isinstance(token, str):
        raise ValueError("jupiter_session is the access token from orders_verify / orders_sign_in")
    return {"X-Jupiter-Session": token}


def _family(family: str) -> str:
    if family not in ("price", "dca"):
        raise ValueError("family must be 'price' or 'dca', got {0!r}".format(family))
    return family


def _drop_none(d: Dict[str, Any]) -> Dict[str, Any]:
    return {k: v for k, v in d.items() if v is not None}


def limit_order(
    input_mint: str,
    output_mint: str,
    amount: Any,
    *,
    target_usd: Optional[float] = None,
    target_mc_usd: Optional[float] = None,
    trailing_bps: Optional[int] = None,
    tp_usd: Optional[float] = None,
    sl_usd: Optional[float] = None,
    slippage_bps: Optional[int] = None,
    expires_in_secs: Optional[int] = None,
) -> Dict[str, Any]:
    """An order intent for `plan_orders`: a limit (`target_usd` or
    `target_mc_usd`) or a trailing order (`trailing_bps`, 50 to 9000), exactly
    one. `tp_usd` with `sl_usd` arms a take-profit and stop-loss on what it
    buys. `amount` is base units of `input_mint`. Expiry defaults to 7 days
    from signing, at most 30."""
    return _drop_none(
        {
            "kind": "limit",
            "input_mint": input_mint,
            "output_mint": output_mint,
            "amount": str(amount),
            "target_usd": target_usd,
            "target_mc_usd": target_mc_usd,
            "trailing_bps": trailing_bps,
            "tp_usd": tp_usd,
            "sl_usd": sl_usd,
            "slippage_bps": slippage_bps,
            "expires_in_secs": expires_in_secs,
        }
    )


def tp_sl_order(
    input_mint: str,
    output_mint: str,
    amount: Any,
    *,
    tp_usd: Optional[float] = None,
    sl_usd: Optional[float] = None,
    expires_in_secs: Optional[int] = None,
) -> Dict[str, Any]:
    """An intent to sell `amount` of a held `input_mint` into `output_mint` at
    a take-profit, a stop-loss, or both (one fills, the other cancels)."""
    return _drop_none(
        {
            "kind": "tp_sl",
            "input_mint": input_mint,
            "output_mint": output_mint,
            "amount": str(amount),
            "tp_usd": tp_usd,
            "sl_usd": sl_usd,
            "expires_in_secs": expires_in_secs,
        }
    )


def dca_order(
    input_mint: str,
    output_mint: str,
    per_order_amount: Any,
    count: int,
    interval_seconds: int,
    *,
    band_trigger_mint: Optional[str] = None,
    min_price_usd: Optional[float] = None,
    max_price_usd: Optional[float] = None,
    min_mc_usd: Optional[float] = None,
    max_mc_usd: Optional[float] = None,
) -> Dict[str, Any]:
    """A DCA intent: `count` rounds (2 to 1000) of `per_order_amount`, every
    `interval_seconds` (60 to one year). A band (`band_trigger_mint` plus a
    min and/or max price, or a min and/or max market cap, one kind) makes a
    round fill only while the trigger mint is inside it."""
    intent: Dict[str, Any] = {
        "kind": "dca",
        "input_mint": input_mint,
        "output_mint": output_mint,
        "per_order_amount": str(per_order_amount),
        "count": int(count),
        "interval_seconds": int(interval_seconds),
    }
    bounds = _drop_none(
        {
            "min_price_usd": min_price_usd,
            "max_price_usd": max_price_usd,
            "min_mc_usd": min_mc_usd,
            "max_mc_usd": max_mc_usd,
        }
    )
    if band_trigger_mint is not None or bounds:
        if band_trigger_mint is None:
            raise ValueError("a band needs band_trigger_mint (the volatile leg)")
        intent["band"] = dict(bounds, trigger_mint=band_trigger_mint)
    return intent


def _confirmed(confirm: Any, what: str) -> None:
    if confirm is not True:
        raise ValueError(
            "confirm must be True to {0}. Nothing was sent.".format(what)
        )


def _perp_body(
    coin: str,
    direction: str,
    leverage: Any,
    capital_usd: Any,
    stop_loss_pct: Any,
    take_profit_pct: Any,
    name: Optional[str],
    practice: bool,
    confirmation_text: Optional[str] = None,
    break_even: Optional[bool] = None,
    trail: Optional[bool] = None,
    trail_fraction: Optional[float] = None,
    rules: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    # Only the shape is checked here. Every gate is the server's, including
    # the market's maximum leverage, the stop against liquidation and the
    # acknowledgement (above 10x, or the stop-room warning): it reads live
    # prices. The coin is sent exactly as given (kPEPE stays kPEPE).
    body: Dict[str, Any] = {
        "coin": coin,
        "direction": _perp.check_direction(direction, with_rules=rules is not None),
        "leverage": _perp.check_leverage(leverage),
        "capitalUsd": capital_usd,
        "stopLossPct": stop_loss_pct,
        "practice": bool(practice),
    }
    if take_profit_pct is not None:
        body["takeProfitPct"] = take_profit_pct
    if name is not None:
        body["name"] = name
    if confirmation_text is not None:
        body["confirmationText"] = confirmation_text
    # Left out, the server runs its defaults (both on, the trail 3%).
    if break_even is not None:
        body["breakEven"] = bool(break_even)
    if trail is not None:
        body["trail"] = bool(trail)
    if trail_fraction is not None:
        body["trailFraction"] = _perp.check_trail_fraction(trail_fraction)
    if rules is not None:
        body["rules"] = dict(rules)
    return body


def _batch_target(agent_ids: Optional[Sequence[str]], all_agents: bool) -> Dict[str, Any]:
    """The body of a batch exit or withdraw: named agents, or all of them, never both."""
    if isinstance(agent_ids, str):
        raise TypeError("agent_ids is a list of ids, not one string")
    ids = list(agent_ids or [])
    if ids and all_agents:
        raise ValueError("pass agent_ids or all_agents=True, not both")
    if not ids and not all_agents:
        raise ValueError("name the agents in agent_ids, or pass all_agents=True")
    return {"all": True} if all_agents else {"agent_ids": ids}


def _to_sol_body(to_sol: Optional[bool]) -> Dict[str, Any]:
    """The optional exit-to-SOL choice of an exit. Omitted, the server applies the
    agent's own `exit_to_sol` setting (default True)."""
    if to_sol is None:
        return {}
    if not isinstance(to_sol, bool):
        raise TypeError("to_sol must be a bool or None")
    return {"to_sol": to_sol}


def _preset_body(name: str, overrides: Mapping[str, Any], dex: Optional[str]) -> Dict[str, Any]:
    return {"name": name, "overrides": dict(overrides), "dex": dex}


def _evm_prefix(public: bool) -> str:
    return "/public/evm" if public else "/v1/evm"


_PLAN_SHAPE_WORD = {"spot": "spot", "curve": "curve", "bid_ask": "bid-ask"}


def _evm_plan_sentence(text: str, shape: Optional[str], one_sided: Optional[str]) -> str:
    """The plan sentence with a shape and a side appended in the grammar's
    own words: ", curve shape", ", one sided below"."""
    out = text.rstrip().rstrip(".")
    if shape is not None:
        word = _PLAN_SHAPE_WORD.get(shape)
        if word is None:
            raise ValueError(
                "shape is one of {0}, got {1!r}".format(", ".join(_evm.PLAN_SHAPES), shape)
            )
        out += ", {0} shape".format(word)
    if one_sided is not None:
        if one_sided not in _evm.ONE_SIDED:
            raise ValueError("one_sided is below or above, got {0!r}".format(one_sided))
        out += ", one sided {0}".format(one_sided)
    return out if (shape is not None or one_sided is not None) else text


def _chain_ids(chains: Union[str, Sequence[str]]) -> List[str]:
    """Chain ids as the API names them. `bnb` is `bsc`. Raises `ValueError`
    for an id outside `ponk.evm.CHAINS`, before a request is sent."""
    items = [chains] if isinstance(chains, str) else list(chains)
    out: List[str] = []
    for item in items:
        if not isinstance(item, str):
            raise ValueError("a chain id is a string, got {0!r}".format(item))
        for part in item.split(","):
            word = part.strip().lower()
            if not word:
                continue
            if word == "bnb":
                word = "bsc"
            if word not in _evm.CHAINS:
                raise ValueError(
                    "unknown chain {0!r}: chains are {1}, or \"all\"".format(
                        part.strip(), ", ".join(_evm.CHAINS)
                    )
                )
            if word not in out:
                out.append(word)
    return out


def _chains_param(chains: Union[str, Sequence[str], None]) -> Optional[str]:
    """The `chains` query value: a comma list of chain ids, or `all`. `None`
    sends nothing, so a public read covers every chain and a signed-in read
    the account's saved filter (`feed_prefs`)."""
    if chains is None:
        return None
    if isinstance(chains, str) and chains.strip().lower() == "all":
        return "all"
    ids = _chain_ids(chains)
    if not ids:
        return None
    return ",".join(ids)


def _seg(value: str) -> str:
    """Percent-encode one path segment, so an id can never change the route."""
    return urllib.parse.quote(str(value), safe="")


def _decode(raw: bytes) -> Any:
    """Decode a body as JSON, falling back to the text the server actually sent."""
    if not raw:
        return None
    text = raw.decode("utf-8", errors="replace")
    try:
        return json.loads(text)
    except ValueError:
        return text
