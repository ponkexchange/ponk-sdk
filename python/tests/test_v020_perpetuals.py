"""0.20.0: Perpetuals parity with the live API.

Break-even and the trailing stop on create and preview, the sentence that
acknowledges a trade above 10x, the agent's Solana funding limits and
Solana payout, the public order book and the agents' real trades, and the
delete rule. Same stub-opener approach as test_client.py: no test opens a
socket. Payloads follow `routes/perp_agents.rs` (`preview`, `get_one`,
`acknowledge_in`, `exit_agent`), `routes/perp.rs` (`book_json`) and
`routes/perp_results.rs` (`row`, `summary`).
"""

from __future__ import annotations

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import ponk  # noqa: E402
from ponk import (  # noqa: E402
    PerpAcknowledged,
    PerpAgent,
    PerpExit,
    PerpOrderBook,
    PerpPreview,
    PerpResults,
    PonkClient,
    perpetuals,
)
from tests.test_client import StubOpener, client  # noqa: E402

BASE = "https://example.test/api"
AGENT = "0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2b"
GAP = "I understand a gap can liquidate me"


def keyless(payload, status=200):
    opener = StubOpener(payload, status)
    return PonkClient(base_url=BASE, opener=opener), opener


class TestVersion(unittest.TestCase):
    def test_version_is_at_least_0_20_0(self):
        self.assertGreaterEqual(tuple(int(x) for x in ponk.__version__.split(".")), (0, 20, 0))


class TestHelpers(unittest.TestCase):
    def test_the_gap_sentence_is_the_servers(self):
        self.assertEqual(perpetuals.HIGH_LEVERAGE_ACK_PHRASE, GAP)
        self.assertEqual(ponk.HIGH_LEVERAGE_ACK_PHRASE, GAP)

    def test_confirmation_ask_reads_high_leverage(self):
        self.assertEqual(perpetuals.confirmation_ask({"name": "BTC", "ticket": {"highLeverage": True}}), GAP)
        self.assertEqual(perpetuals.confirmation_ask({"name": "BTC", "ticket": {"highLeverage": False}}), "BTC")
        ack = PerpAcknowledged.from_dict({"ok": False, "needsConfirmation": True, "highLeverage": True, "name": "BTC"})
        self.assertTrue(ack.high_leverage)
        self.assertEqual(perpetuals.confirmation_ask(ack), GAP)

    def test_trail_fraction_is_checked_before_sending(self):
        self.assertEqual(perpetuals.check_trail_fraction(0.05), 0.05)
        for bad in (0.001, 0.6, True, "0.03"):
            with self.assertRaises(ValueError):
                perpetuals.check_trail_fraction(bad)


class TestStopManagement(unittest.TestCase):
    PREVIEW = {
        "ok": True,
        "network": "mainnet",
        "practice": False,
        "name": "BTC",
        "ticket": {"sentence": "Long BTC 3x", "highLeverage": False, "needsConfirmation": False},
        "fees": None,
        "needsConfirmation": False,
        "confirmationWarnings": [],
        "warnings": [],
        "breakEven": False,
        "trail": True,
        "trailFraction": 0.05,
        "breakEvenAtPx": None,
        "trailStartsAtPx": 106.0,
    }

    def test_preview_sends_only_what_was_set_and_reads_the_steps(self):
        c, opener = client(self.PREVIEW)
        p = c.preview_perp_agent(
            coin="BTC", direction="long", leverage=3, capital_usd="200", stop_loss_pct="3",
            break_even=False, trail_fraction=0.05,
        )
        body = opener.calls[0]["body"]
        self.assertEqual(opener.calls[0]["url"], BASE + "/v1/perp-agents/preview")
        self.assertIs(body["breakEven"], False)
        self.assertEqual(body["trailFraction"], 0.05)
        self.assertNotIn("trail", body, "left out means the server's default")
        self.assertIsInstance(p, PerpPreview)
        self.assertIs(p.break_even, False)
        self.assertEqual(p.trail_fraction, 0.05)
        self.assertIsNone(p.break_even_at_px)
        self.assertEqual(p.trail_starts_at_px, 106.0)

    def test_create_refuses_a_trail_outside_the_range_without_sending(self):
        c, opener = client({})
        with self.assertRaises(ValueError):
            c.create_perp_agent(coin="BTC", direction="long", leverage=3, capital_usd="200", stop_loss_pct="3", trail_fraction=0.9)
        self.assertEqual(opener.calls, [])

    def test_create_above_10x_passes_the_typed_sentence(self):
        c, opener = client({"id": AGENT, "network": "mainnet", "ticket": "Long BTC 20x", "warnings": [], "next": "Authorize the agent, then fund its Hyperliquid account."})
        c.create_perp_agent(coin="BTC", direction="long", leverage=20, capital_usd="200", stop_loss_pct="1", confirmation_text=GAP, trail=False)
        body = opener.calls[0]["body"]
        self.assertEqual(body["confirmationText"], GAP)
        self.assertIs(body["trail"], False)


class TestAgentRead(unittest.TestCase):
    def test_config_settings_and_solana_funding(self):
        c, _ = client({
            "id": AGENT,
            "status": "active",
            "agentAccount": None,
            "account": {"unavailable": "The agent's Hyperliquid account is made when you authorize it."},
            "exitFeeBps": 100,
            "solFunding": {"maxUsd": 250, "dailyMaxUsd": 1000},
            "config": {"network": "mainnet", "coin": "BTC", "direction": "long", "leverage": 3, "capitalUsd": "200", "stopLossPct": "3",
                       "takeProfitPct": None, "practice": False, "warnings": [], "acknowledged": [], "breakEven": True, "trail": False, "trailFraction": 0.03},
            "decision": None,
            "realized": None,
            "exit": None,
        })
        a = c.perp_agent(AGENT)
        self.assertIsInstance(a, PerpAgent)
        self.assertEqual(a.sol_funding.max_usd, 250)
        self.assertEqual(a.sol_funding.daily_max_usd, 1000)
        self.assertIs(a.config.trail, False)
        self.assertEqual(a.config.trail_fraction, 0.03)

    def test_no_solana_funding_reads_none(self):
        c, _ = client({"id": AGENT, "status": "active", "solFunding": None, "config": None})
        self.assertIsNone(c.perp_agent(AGENT).sol_funding)

    def test_exit_names_a_solana_payout(self):
        c, _ = client({"status": "requested", "destination": "SoLWaLLet111", "solanaPayout": {"wallet": "SoLWaLLet111", "usdcAccount": "UsdcAcc111"}, "exitFeeBps": 100, "sentence": "Closing and withdrawing."})
        e = c.exit_perp_agent(AGENT, confirm=True)
        self.assertIsInstance(e, PerpExit)
        self.assertEqual(e.solana_payout["usdcAccount"], "UsdcAcc111")


class TestPublicReads(unittest.TestCase):
    def test_order_book(self):
        c, opener = keyless({"market": "perp:hyperliquid:BTC", "coin": "BTC", "asOf": 1700000000000,
                             "bids": [{"px": 100.0, "sz": 0.5, "n": 1}], "asks": [{"px": 101.0, "sz": 2.0, "n": 3}], "mid": 100.5, "spread": 1.0})
        b = c.perp_order_book("BTC", sig_figs=3)
        self.assertEqual(opener.calls[0]["url"], BASE + "/public/perp/markets/BTC/book?sigFigs=3")
        self.assertIsInstance(b, PerpOrderBook)
        self.assertEqual(b.bids[0].px, 100.0)
        self.assertEqual(b.asks[0].n, 3)
        self.assertEqual(b.mid, 100.5)

    def test_order_book_full_precision_and_bad_grouping(self):
        c, opener = keyless({"bids": [], "asks": [], "mid": None, "spread": None})
        b = c.perp_order_book("BTC")
        self.assertEqual(opener.calls[0]["url"], BASE + "/public/perp/markets/BTC/book")
        self.assertIsNone(b.mid)
        with self.assertRaises(ValueError):
            c.perp_order_book("BTC", sig_figs=7)

    def test_results_open_trade_has_no_result(self):
        c, opener = keyless({
            "asOf": 1700000000000,
            "market": "perp:hyperliquid:BTC",
            "rows": [
                {"identity": {"name": "alice", "slug": "alice"}, "coin": "BTC", "side": "long", "leverage": 3, "status": "closed",
                 "openedAt": "2026-12-01T10:00:00+00:00", "closedAt": "2026-12-01T12:00:00+00:00", "entryPx": 100.0, "exitPx": 110.0,
                 "realizedUsd": 25.5, "roePct": 12.75, "marginUsd": 200.0},
                {"identity": {"name": None, "slug": None}, "coin": "BTC", "side": "short", "leverage": 2, "status": "open",
                 "openedAt": "2026-12-02T10:00:00+00:00", "closedAt": None, "entryPx": 3000.0, "exitPx": None,
                 "realizedUsd": None, "roePct": None, "marginUsd": 150.0},
            ],
            "summary": {"closed": 1, "won": 1, "realizedUsd": 25.5},
        })
        r = c.perp_results(market="BTC", limit=5)
        self.assertEqual(opener.calls[0]["url"], BASE + "/public/perp/results?market=BTC&limit=5")
        self.assertIsInstance(r, PerpResults)
        self.assertEqual(r.rows[0].roe_pct, 12.75)
        self.assertIsNone(r.rows[1].realized_usd)
        self.assertEqual(r.summary["won"], 1)
        with self.assertRaises(ValueError):
            c.perp_results(limit=101)


class TestDelete(unittest.TestCase):
    def test_a_perpetuals_refusal_is_a_conflict(self):
        c, _ = client({"error": {"code": "conflict", "message": "This agent still holds $12.40 on Hyperliquid. Close and withdraw first, then delete. Deleting never moves funds."}}, status=409)
        with self.assertRaises(ponk.PonkConflictError) as cm:
            c.delete_agent(AGENT)
        self.assertIn("Close and withdraw first", str(cm.exception))


if __name__ == "__main__":
    unittest.main()
