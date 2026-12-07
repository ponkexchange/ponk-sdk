//! Constants and pure helpers for Perpetuals agents on Hyperliquid.
//!
//! A Perpetuals agent is one typed trade: a market, a direction (long or
//! short), isolated leverage, the USDC it trades with and a stop that is
//! always set. The server builds the ticket from Hyperliquid's live prices and
//! refuses one its gates refuse; this module holds the vocabulary, the request
//! body ([`PerpTrade`]), the shape checks this crate makes before sending and
//! the high leverage warning. Nothing in it sends a request.
//!
//! Leverage is the user's choice, up to the market's own maximum on
//! Hyperliquid (the server checks that). Two warnings need the user to
//! acknowledge them: leverage above 10x, and the stop-room warning (a stop
//! inside the liquidation price, but with liquidation closer than twice the
//! stop's distance, where a fast move can pass liquidation before the stop
//! fills). The user types the acknowledgement after reading the warnings,
//! and it goes in [`PerpTrade::confirmation_text`]: above 10x the sentence
//! [`HIGH_LEVERAGE_ACK_PHRASE`], which covers every warning of that trade; at
//! 10x or less, the agent's name ([`confirmation_ask`] says which).
//! A stop at or past the liquidation price (with the safety margin
//! Liquidation Guard keeps) is still refused, with a sentence naming a stop
//! that would work. The user's stop is never loosened and Liquidation Guard
//! never moves it. Once the trade is in profit the agent moves it to
//! break-even and then trails it, only ever toward profit. Liquidation Guard
//! places a stop of its own only when the user's would fire
//! at or past the real liquidation price (or none rests), and moves only its
//! own. Break-even (at +1R) and the trailing stop (from +2R,
//! [`DEFAULT_TRAIL_FRACTION`] behind the best price) are on unless
//! [`PerpTrade::break_even`] or [`PerpTrade::trail`] switches them off.
//!
//! Only the server knows the stop-room warning, because it reads the live
//! price, so the preview is the authority: [`needs_confirmation`] given a
//! [`crate::PerpPreview`] reads its own `needs_confirmation`, and its
//! `confirmation_warnings` is what the typed text acknowledges. Given a
//! leverage it answers the leverage half only.
//!
//! ```
//! use ponk::perpetuals::{self, PerpTrade};
//!
//! assert_eq!(perpetuals::market_id("BTC"), "perp:hyperliquid:BTC");
//! let trade = PerpTrade::new("BTC", "long", 3, "500", "3").take_profit_pct("10");
//! assert!(trade.check().is_ok());
//! assert!(!perpetuals::needs_confirmation(3));
//! let high = PerpTrade::new("BTC", "long", 20, "500", "3")
//!     .confirmation_text(perpetuals::HIGH_LEVERAGE_ACK_PHRASE)
//!     .trail_fraction(0.05);
//! assert!(high.check().is_ok());
//! assert!(perpetuals::needs_confirmation(20));
//!
//! // At 5x a 4% stop can still need the name: the preview says so.
//! let preview: ponk::PerpPreview = serde_json::from_str(
//!     r#"{"ok":true,"needsConfirmation":true,"confirmationWarnings":["Liquidation is about 8.9% away."]}"#,
//! ).unwrap();
//! assert!(perpetuals::needs_confirmation(&preview));
//! ```
//!
//! Units, everywhere on the Perpetuals routes: decimal figures the server
//! keeps exactly (capital, realized net, balances, ledger amounts) are
//! strings; figures computed from live prices (the ticket, marks, liquidation
//! prices, funding rates) are numbers. A figure the server could not read is
//! `None`, never 0. Funding and fee rates are fractions; percents are named
//! `..._pct`.

use serde::Serialize;

use crate::Error;

/// The one Perpetuals venue.
pub const VENUE: &str = "hyperliquid";

/// Above this leverage the server asks for the high leverage warning to be
/// acknowledged with [`HIGH_LEVERAGE_ACK_PHRASE`], typed by the user. It is
/// not a cap: an agent can run up to its market's own maximum on Hyperliquid.
pub const HIGH_LEVERAGE_ABOVE: u32 = 10;

/// The high leverage warning, word for word as the server and the app state it
/// on the confirm step above 10x. Show it before asking for the sentence.
pub const HIGH_LEVERAGE_WARNING: &str =
    "Above 10x a sudden 4% price jump can pass the liquidation price before any stop fills.";

/// What the user types to acknowledge a trade above 10x (a 20x position is
/// liquidated about 3.75% away, so one 4% gap passes the stop and liquidation
/// together). The server compares it ignoring case, the spacing between words
/// and a closing full stop; the agent's name no longer acknowledges it.
pub const HIGH_LEVERAGE_ACK_PHRASE: &str = "I understand a gap can liquidate me";

/// How far the trailing stop sits behind the best price when not set: 3%.
pub const DEFAULT_TRAIL_FRACTION: f64 = 0.03;

/// The trail distance the server takes, as a fraction: 0.2% to 50%.
pub const TRAIL_FRACTION_MIN: f64 = 0.002;
/// See [`TRAIL_FRACTION_MIN`].
pub const TRAIL_FRACTION_MAX: f64 = 0.5;

/// The order book groupings Hyperliquid serves (`sig_figs`); `None` is full
/// precision.
pub const BOOK_SIG_FIGS: [u32; 4] = [2, 3, 4, 5];

/// At most this many public trades per
/// [`Client::perp_results`](crate::Client::perp_results) read.
pub const MAX_RESULTS: u32 = 100;

/// What the user types to go ahead with a trade that needs it:
/// [`HIGH_LEVERAGE_ACK_PHRASE`] when it is above 10x, otherwise the agent's
/// `name`. The user types it; a client never fills it in.
pub fn confirmation_ask(high_leverage: bool, name: &str) -> String {
    if high_leverage {
        HIGH_LEVERAGE_ACK_PHRASE.to_string()
    } else {
        name.to_string()
    }
}

/// Hyperliquid's smallest order, in USDC: the least an agent trades with.
pub const MIN_CAPITAL_USD: u32 = 10;

/// The two sides. The agent never reverses the one you chose.
pub const DIRECTIONS: [&str; 2] = ["long", "short"];

/// The custom rule targets [`crate::Client::validate_custom_rules`] takes.
pub const RULE_TARGETS: [&str; 2] = ["perps", "orders"];

/// The orders the markets board takes (`sort=`), largest first.
pub const MARKET_SORTS: [&str; 5] = ["volume", "oi", "change", "funding", "leverage"];

/// The candle intervals Hyperliquid serves.
pub const CANDLE_INTERVALS: [&str; 14] = [
    "1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "8h", "12h", "1d", "3d", "1w", "1M",
];

/// At most this many candles per read (fewer at 1w and 1M).
pub const MAX_CANDLE_BARS: u32 = 5000;

/// At most this many days of funding history per read.
pub const MAX_FUNDING_DAYS: u32 = 30;

/// A stop is a percent from the price, more than 0 and under this.
pub const MAX_STOP_PCT: u32 = 90;

/// `perp:hyperliquid:<COIN>`, the id the market routes take. The coin is
/// kept exactly as given: Hyperliquid's coins are case sensitive (`kPEPE`).
/// An id that already starts with `perp:` comes back as it is.
pub fn market_id(coin: &str) -> String {
    let coin = coin.trim();
    if coin.starts_with("perp:") {
        coin.to_string()
    } else {
        format!("perp:{VENUE}:{coin}")
    }
}

/// The coin of a market id (`perp:hyperliquid:BTC` is `BTC`); a bare coin
/// comes back as it is.
pub fn coin_of(market: &str) -> &str {
    market.strip_prefix("perp:hyperliquid:").unwrap_or(market)
}

/// `Ok` for 1 or more. Only the shape is checked here: how high a market goes
/// is the server's to say, up to the market's own maximum on Hyperliquid and
/// above 10x with the warning acknowledged ([`needs_confirmation`]).
pub fn check_leverage(leverage: u32) -> Result<u32, Error> {
    if leverage == 0 {
        return Err(Error::InvalidArgument("leverage is a whole number, 1 or more, got 0".into()));
    }
    Ok(leverage)
}

/// Whether the server creates the agent only with its name typed as
/// [`PerpTrade::confirmation_text`].
///
/// Given a preview ([`crate::PerpPreview`], a copilot [`crate::PerpPlanLeg`]
/// or a [`crate::PerpTicket`]), this is the server's own
/// `needs_confirmation`: true above 10x OR with the stop-room warning. Only
/// the preview knows about the stop-room warning, because it reads the live
/// price, so the preview is the authority; show its `confirmation_warnings`
/// before asking for the name. A refused preview, or an answer without the
/// flag, is `false`.
///
/// Given a leverage, this is the leverage half only: true above 10x, where
/// [`HIGH_LEVERAGE_WARNING`] is shown. A trade at 10x or less can still need
/// the name when its stop leaves too little room before liquidation.
pub fn needs_confirmation(source: impl NeedsConfirmation) -> bool {
    source.needs_confirmation()
}

/// What [`needs_confirmation`] reads: a leverage, or the server's preview,
/// plan leg or ticket.
pub trait NeedsConfirmation {
    /// See [`needs_confirmation`].
    fn needs_confirmation(&self) -> bool;
}

impl NeedsConfirmation for u32 {
    fn needs_confirmation(&self) -> bool {
        *self > HIGH_LEVERAGE_ABOVE
    }
}

impl NeedsConfirmation for &crate::PerpPreview {
    fn needs_confirmation(&self) -> bool {
        self.needs_confirmation == Some(true)
    }
}

impl NeedsConfirmation for &crate::PerpPlanLeg {
    fn needs_confirmation(&self) -> bool {
        self.needs_confirmation == Some(true)
    }
}

impl NeedsConfirmation for &crate::PerpTicket {
    fn needs_confirmation(&self) -> bool {
        self.needs_confirmation == Some(true)
    }
}

/// The body of `POST /v1/perp-agents` and its preview: one typed trade.
///
/// Money and percents are strings so they stay exact (`"500"`, `"3"`,
/// `"2.5"`); the server reads them as decimals. `stop_loss_pct` is percent
/// from the entry (3 for 3%) and is required: no position runs without a
/// stop. `name` defaults to the coin on the server. `practice` runs on live
/// mainnet prices with a practice balance and sends nothing. Above 10x
/// `confirmation_text` is [`HIGH_LEVERAGE_ACK_PHRASE`], and at 10x or less
/// with the stop-room warning the agent's name, as the user typed it after
/// the warnings. `break_even`, `trail` and `trail_fraction` are left out
/// unless set, so the server runs its defaults (both on, the trail 3%). The
/// coin is sent exactly as given (`kPEPE` stays `kPEPE`).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PerpTrade {
    pub coin: String,
    pub direction: String,
    pub leverage: u32,
    pub capital_usd: String,
    pub stop_loss_pct: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take_profit_pct: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub practice: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmation_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub break_even: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trail: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trail_fraction: Option<f64>,
    /// A custom rule set ([`crate::Client::set_perp_agent_rules`] documents
    /// its shape). With one, `direction` may be `both`. Switched off for
    /// accounts until Ponk turns custom rules on: a trade with rules is
    /// refused until then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<serde_json::Value>,
}

impl PerpTrade {
    /// A live trade. `direction` is `long` or `short`.
    pub fn new(
        coin: impl Into<String>,
        direction: impl Into<String>,
        leverage: u32,
        capital_usd: impl Into<String>,
        stop_loss_pct: impl Into<String>,
    ) -> Self {
        Self {
            coin: coin.into(),
            direction: direction.into(),
            leverage,
            capital_usd: capital_usd.into(),
            stop_loss_pct: stop_loss_pct.into(),
            take_profit_pct: None,
            name: None,
            practice: false,
            confirmation_text: None,
            break_even: None,
            trail: None,
            trail_fraction: None,
            rules: None,
        }
    }

    /// Run the agent on a custom rule set. With rules `direction` may be
    /// `both`, each `open` rule naming its side.
    pub fn rules(mut self, rules: serde_json::Value) -> Self {
        self.rules = Some(rules);
        self
    }

    /// Move the stop to break-even once the trade has gained its stop
    /// distance (1R). Left unset, it is on.
    pub fn break_even(mut self, on: bool) -> Self {
        self.break_even = Some(on);
        self
    }

    /// Trail the stop behind the best price once the trade has gained 2R.
    /// Left unset, it is on.
    pub fn trail(mut self, on: bool) -> Self {
        self.trail = Some(on);
        self
    }

    /// How far the trail sits behind the best price, a fraction (0.03 is
    /// 3%), 0.002 to 0.5. Checked by [`PerpTrade::check`].
    pub fn trail_fraction(mut self, fraction: f64) -> Self {
        self.trail_fraction = Some(fraction);
        self
    }

    /// A take-profit, percent from the entry.
    pub fn take_profit_pct(mut self, pct: impl Into<String>) -> Self {
        self.take_profit_pct = Some(pct.into());
        self
    }

    /// The agent's name, 80 characters at most.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Practice mode: live mainnet prices, a practice balance, nothing sent.
    pub fn practice(mut self, practice: bool) -> Self {
        self.practice = practice;
        self
    }

    /// Above 10x, or with the stop-room warning (the preview's
    /// `needs_confirmation`): what the user typed after the preview's
    /// `confirmation_warnings`. Above 10x that is
    /// [`HIGH_LEVERAGE_ACK_PHRASE`] (compared ignoring case, the spacing
    /// between words and a closing full stop), which acknowledges every
    /// warning of the trade; at 10x or less it is the agent's name, compared
    /// exactly after trimming except its market ticker, which compares in any
    /// case (`btc` matches `BTC`). Without it the server answers 422 with the
    /// warnings and creates nothing.
    pub fn confirmation_text(mut self, typed: impl Into<String>) -> Self {
        self.confirmation_text = Some(typed.into());
        self
    }

    /// The shape checks this crate makes before sending: leverage 1 or more
    /// and the side, in the server's words. Every other gate is the server's,
    /// including the market's maximum leverage, because it reads live prices.
    pub fn check(&self) -> Result<(), Error> {
        check_leverage(self.leverage)?;
        let both_with_rules = self.direction == "both" && self.rules.is_some();
        if !both_with_rules && !DIRECTIONS.contains(&self.direction.as_str()) {
            let said = if self.rules.is_some() { "Say long, short or both." } else { "Say long or short." };
            return Err(Error::InvalidArgument(said.into()));
        }
        if let Some(f) = self.trail_fraction {
            if !(TRAIL_FRACTION_MIN..=TRAIL_FRACTION_MAX).contains(&f) {
                return Err(Error::InvalidArgument("The trail must sit between 0.2% and 50% behind the best price.".into()));
            }
        }
        Ok(())
    }
}
