"""Constants and pure helpers for Perpetuals agents on Hyperliquid.

A Perpetuals agent is one typed trade: a market, a direction (long or short),
isolated leverage, the USDC it trades with and a stop that is always set. The
server builds the ticket from Hyperliquid's live prices and refuses one its
gates refuse; this module only holds the vocabulary, the shape checks this
client makes before sending and the high leverage warning. Nothing in it
sends a request.

Leverage is the user's choice, up to the market's own maximum on
Hyperliquid (the server checks that). Two warnings need the user to
acknowledge them: leverage above 10x, and the stop-room warning (a stop
inside the liquidation price, but with liquidation closer than twice the
stop's distance, where a fast move can pass liquidation before the stop
fills). Each is acknowledged by text the user types after reading the
warnings, sent as `confirmation_text`: above 10x the sentence
`HIGH_LEVERAGE_ACK_PHRASE` ("I understand a gap can liquidate me"), which
covers every warning of that trade and is compared ignoring case, the
spacing between words and a closing full stop; at 10x or less, the agent's
name. `confirmation_ask(preview)` says which. A stop at or
past the liquidation price (with the safety margin Liquidation Guard keeps)
is still refused, with a sentence naming a stop that would work. The
user's stop is never loosened and Liquidation Guard never moves it. Once
the trade is in profit the agent moves it to break-even and then trails
it, only ever toward profit. Liquidation Guard places a stop of its own
only when the user's would fire too close to the real liquidation price or
past it (or none rests), keeps one, moves only its own, and cancels it once
the user's stop fires first with room again.

Only the server knows the stop-room warning, because it reads the live
price, so the preview is the authority: `needs_confirmation(preview)` reads
the preview's own `needs_confirmation`, and `preview.confirmation_warnings`
is what the typed text acknowledges. `needs_confirmation(leverage)` with a
whole number answers the leverage half only.

Break-even and the trailing stop are the agent's own stop management: once
the trade has gained its stop distance (1R) the stop moves to break-even,
and from 2R it trails the best price, `DEFAULT_TRAIL_FRACTION` behind
unless `trail_fraction` says otherwise. Both are on unless
`break_even=False` or `trail=False`.

    from ponk import perpetuals

    perpetuals.market_id("BTC")              # 'perp:hyperliquid:BTC'
    perpetuals.check_leverage(20)            # 20
    perpetuals.needs_confirmation(20)        # True: above 10x
    perpetuals.needs_confirmation(preview)   # the server's answer, both warnings
    perpetuals.HIGH_LEVERAGE_WARNING         # the sentence to show first above 10x
    perpetuals.confirmation_ask(preview)     # what the user types: the gap sentence, or the name

Units, everywhere on the Perpetuals routes: decimal figures the server keeps
exactly (capital, realized net, balances, ledger amounts) arrive as strings;
figures computed from live prices (the ticket, marks, liquidation prices,
funding rates) arrive as numbers. A figure the server could not read is
``None``, never 0. Funding and fee rates are fractions; percents are named
``..._pct``.
"""

from __future__ import annotations

from typing import Any, Mapping, Tuple

__all__ = [
    "VENUE",
    "HIGH_LEVERAGE_ABOVE",
    "HIGH_LEVERAGE_WARNING",
    "HIGH_LEVERAGE_ACK_PHRASE",
    "MIN_CAPITAL_USD",
    "DEFAULT_TRAIL_FRACTION",
    "TRAIL_FRACTION_MIN",
    "TRAIL_FRACTION_MAX",
    "BOOK_SIG_FIGS",
    "MAX_RESULTS",
    "DIRECTIONS",
    "RULE_TARGETS",
    "MARKET_SORTS",
    "CANDLE_INTERVALS",
    "MAX_CANDLE_BARS",
    "MAX_FUNDING_DAYS",
    "MAX_STOP_PCT",
    "market_id",
    "coin_of",
    "check_leverage",
    "needs_confirmation",
    "check_direction",
    "check_trail_fraction",
    "confirmation_ask",
]

#: The one Perpetuals venue.
VENUE = "hyperliquid"

#: Above this leverage the server asks for the high leverage warning to be
#: acknowledged with `HIGH_LEVERAGE_ACK_PHRASE`, typed by the user. It is not
#: a cap: an agent can run up to its market's own maximum on Hyperliquid.
HIGH_LEVERAGE_ABOVE = 10

#: The high leverage warning, word for word as the server and the app state
#: it on the confirm step above 10x. Show it before asking for the sentence.
HIGH_LEVERAGE_WARNING = (
    "Above 10x a sudden 4% price jump can pass the liquidation price before any stop fills."
)

#: What the user types to acknowledge a trade above 10x (a 20x position is
#: liquidated about 3.75% away, so one 4% gap passes the stop and liquidation
#: together). The server compares it ignoring case, the spacing between
#: words and a closing full stop; the agent's name no longer acknowledges it.
HIGH_LEVERAGE_ACK_PHRASE = "I understand a gap can liquidate me"

#: How far the trailing stop sits behind the best price when not set: 3%.
DEFAULT_TRAIL_FRACTION = 0.03

#: The trail distance the server takes, as a fraction: 0.2% to 50%.
TRAIL_FRACTION_MIN = 0.002
TRAIL_FRACTION_MAX = 0.5

#: The order book groupings Hyperliquid serves (`sig_figs`); absent is full
#: precision.
BOOK_SIG_FIGS: Tuple[int, ...] = (2, 3, 4, 5)

#: At most this many public trades per `perp_results` read.
MAX_RESULTS = 100

#: Hyperliquid's smallest order, in USDC: the least an agent trades with.
MIN_CAPITAL_USD = 10

#: The two sides. The agent never reverses the one you chose.
DIRECTIONS: Tuple[str, ...] = ("long", "short")

#: The orders the markets board takes (`sort=`), largest first.
MARKET_SORTS: Tuple[str, ...] = ("volume", "oi", "change", "funding", "leverage")

#: The candle intervals Hyperliquid serves.
CANDLE_INTERVALS: Tuple[str, ...] = (
    "1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "8h", "12h", "1d", "3d", "1w", "1M",
)

#: At most this many candles per read (fewer at 1w and 1M).
MAX_CANDLE_BARS = 5000

#: At most this many days of funding history per read.
MAX_FUNDING_DAYS = 30

#: A stop is a percent from the price, more than 0 and under this.
MAX_STOP_PCT = 90


def market_id(coin: str) -> str:
    """`perp:hyperliquid:<COIN>`, the id the market routes take.

    The coin is kept exactly as given: Hyperliquid's coins are case sensitive
    (`kPEPE`). The market routes also take a bare coin.
    """
    if not isinstance(coin, str) or not coin.strip():
        raise ValueError("Name a Hyperliquid market, like BTC.")
    coin = coin.strip()
    if coin.startswith("perp:"):
        return coin
    return "perp:{0}:{1}".format(VENUE, coin)


def coin_of(market: str) -> str:
    """The coin of a market id (`perp:hyperliquid:BTC` is `BTC`); a bare coin
    comes back as it is."""
    prefix = "perp:{0}:".format(VENUE)
    return market[len(prefix):] if market.startswith(prefix) else market


def check_leverage(leverage: Any) -> int:
    """`leverage` as a positive int, or `ValueError`.

    Only the shape is checked here. How high a market goes is the server's to
    say: up to the market's own maximum on Hyperliquid, and above 10x with
    the warning acknowledged (`needs_confirmation`).
    """
    if isinstance(leverage, bool) or not isinstance(leverage, int):
        if isinstance(leverage, float) and leverage.is_integer():
            leverage = int(leverage)
        else:
            raise ValueError("leverage is a whole number, 1 or more, got {0!r}".format(leverage))
    if leverage < 1:
        raise ValueError("leverage is a whole number, 1 or more, got {0!r}".format(leverage))
    return leverage


def needs_confirmation(leverage_or_preview: Any) -> bool:
    """Whether the server creates the agent only with its name typed as
    `confirmation_text`.

    Given a preview (a `PerpPreview`, a copilot `PerpPlanLeg`, a ticket, or
    the same answers as dicts), this is the server's own
    `needs_confirmation`: true above 10x OR with the stop-room warning. Only
    the preview knows about the stop-room warning, because it reads the
    live price, so the preview is the authority; show its
    `confirmation_warnings` before asking for the name.

    Given a whole number, this is the leverage half only: true above 10x,
    where `HIGH_LEVERAGE_WARNING` is shown. A trade at 10x or less can still
    need the name when its stop leaves too little room before liquidation.
    """
    value = leverage_or_preview
    if isinstance(value, Mapping):
        flag = value.get("needsConfirmation", value.get("needs_confirmation"))
        return flag is True
    if not isinstance(value, (int, float)) and hasattr(value, "needs_confirmation"):
        return getattr(value, "needs_confirmation") is True
    return check_leverage(value) > HIGH_LEVERAGE_ABOVE


def check_direction(direction: Any, *, with_rules: bool = False) -> str:
    """`long` or `short`, else `ValueError` with the server's sentence.
    With a custom rule set (`with_rules=True`) `both` is allowed too: each
    `open` rule then names its side."""
    if with_rules and direction == "both":
        return direction
    if direction not in DIRECTIONS:
        raise ValueError("Say long or short." if not with_rules else "Say long, short or both.")
    return direction


#: The custom rule targets `validate_custom_rules` takes.
RULE_TARGETS: Tuple[str, ...] = ("perps", "orders")


def check_trail_fraction(fraction: Any) -> float:
    """`fraction` as a float from 0.002 to 0.5 (0.03 is 3%), else
    `ValueError` with the server's sentence."""
    if isinstance(fraction, bool) or not isinstance(fraction, (int, float)):
        raise ValueError("trail_fraction is a fraction, like 0.03 for 3%, got {0!r}".format(fraction))
    f = float(fraction)
    if not (TRAIL_FRACTION_MIN <= f <= TRAIL_FRACTION_MAX):
        raise ValueError("The trail must sit between 0.2% and 50% behind the best price.")
    return f


def confirmation_ask(preview: Any) -> str:
    """What the user types to go ahead with a trade that needs it.

    Given a preview, a ticket, a copilot leg or an acknowledge answer (or the
    same as dicts): `HIGH_LEVERAGE_ACK_PHRASE` when the trade is above 10x
    (`high_leverage`), otherwise the agent's `name`. The user types it; a
    client never fills it in.
    """
    def get(obj: Any, *keys: str) -> Any:
        for k in keys:
            if isinstance(obj, Mapping) and k in obj:
                return obj[k]
            if not isinstance(obj, Mapping) and hasattr(obj, k):
                return getattr(obj, k)
        return None

    ticket = get(preview, "ticket")
    high = get(preview, "high_leverage", "highLeverage")
    if high is None and ticket is not None and not isinstance(ticket, str):
        high = get(ticket, "high_leverage", "highLeverage")
    if high is True:
        return HIGH_LEVERAGE_ACK_PHRASE
    name = get(preview, "name")
    return name if isinstance(name, str) and name else "the agent's name"
