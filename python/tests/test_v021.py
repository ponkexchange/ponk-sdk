"""0.21.0: parity with the live API.

$PONK holder tiers on the perks read, funding a Perpetuals agent from a
Solana wallet and its Solana payouts, custom rules for Perpetuals agents and
Jupiter orders (switched off for accounts), the hedged LP agent (switched
off for accounts), the exit fee quote with the tier, and the P&L cards after
a close. Same stub-opener approach as test_client.py: no test opens a
socket. Payloads follow `routes/ponk_perks.rs`, `routes/perp_sol_funding.rs`
(`prepare`, `submit`, `view`), `routes/perp_sol_payout.rs` (`payout_json`),
`routes/perp_agents.rs` (`ledger`, `rules_get`, `rules_put`,
`rules_validate`), `routes/order_rules.rs`, `routes/hedges.rs`,
`routes/custody.rs` (`ExitFeeView`, `ExitSnapshotView`) and
`routes/positions.rs` (`PositionCloseCardView`).
"""

from __future__ import annotations

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import ponk  # noqa: E402
from ponk import (  # noqa: E402
    PerpLedger,
    PonkClient,
    PonkError,
    PonkPerks,
)
from tests.test_client import StubOpener, client  # noqa: E402

BASE = "https://example.test/api"
AGENT = "0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2b"
SIG = "5" * 88


def session(payload, status=200, api_key=None):
    opener = StubOpener(payload, status)
    return PonkClient(api_key=api_key, session_token="sess_tok", base_url=BASE, opener=opener), opener


# The live answer of GET /public/ponk/perks/<wallet> for a wallet holding no
# PONK (read 2026-12-07).
PERKS = {
    "mint": "88btj3bmYgR28AqRkc7zPPr7ivb366jrXGkHKA5jpump",
    "thresholdUi": 1000000,
    "balanceUi": 0.0,
    "holds": False,
    "shortfallUi": 1000000.0,
    "discountPercent": 10,
    "tier": "none",
    "nextTier": {"tier": "1m", "thresholdUi": 1000000, "shortfallUi": 1000000.0, "discountPercent": 10},
    "tiers": [
        {"tier": "1m", "thresholdUi": 1000000, "discountPercent": 10},
        {"tier": "5m", "thresholdUi": 5000000, "discountPercent": 20},
    ],
    "managedAgentFee": {
        "baseBps": 800, "effectiveBps": 800, "basePercent": 8.0, "effectivePercent": 8.0,
        "holderBps": 720, "holderPercent": 7.2,
        "tiers": [{"tier": "1m", "bps": 720, "percent": 7.2}, {"tier": "5m", "bps": 640, "percent": 6.4}],
    },
    "exitFee": {
        "baseBps": 100, "effectiveBps": 100, "basePercent": 1.0, "effectivePercent": 1.0,
        "holderBps": 90, "holderPercent": 0.9,
        "tiers": [{"tier": "1m", "bps": 90, "percent": 0.9}, {"tier": "5m", "bps": 80, "percent": 0.8}],
    },
}


class TestVersion(unittest.TestCase):
    def test_version_is_0_21_0(self):
        self.assertGreaterEqual(tuple(int(x) for x in ponk.__version__.split(".")), (0, 21, 0))


class TestTiers(unittest.TestCase):
    def test_the_perks_read_carries_the_tier_and_each_rate_per_tier(self):
        p = PonkPerks.from_dict(PERKS)
        self.assertEqual(p.tier, "none")
        self.assertEqual((p.next_tier.tier, p.next_tier.shortfall_ui), ("1m", 1000000.0))
        self.assertEqual([(t.tier, t.threshold_ui, t.discount_percent) for t in p.tiers], [("1m", 1000000, 10), ("5m", 5000000, 20)])
        self.assertEqual(p.managed_agent_fee.rate_for("5m").bps, 640)
        self.assertEqual(p.exit_fee.rate_for("1m").percent, 0.9)
        self.assertIsNone(p.exit_fee.rate_for("10m"))

    def test_the_top_tier_has_no_next_tier(self):
        p = PonkPerks.from_dict(dict(PERKS, tier="5m", nextTier=None, holds=True, discountPercent=20))
        self.assertEqual(p.tier, "5m")
        self.assertIsNone(p.next_tier)
        self.assertEqual(p.discount_percent, 20)

    def test_an_older_server_without_tiers_still_reads(self):
        p = PonkPerks.from_dict({"holds": False, "managedAgentFee": {"baseBps": 800}})
        self.assertIsNone(p.tier)
        self.assertEqual(p.tiers, [])
        self.assertEqual(p.managed_agent_fee.tiers, [])

    def test_the_constants_match_the_fee_model(self):
        self.assertEqual(ponk.PONK_TIER_THRESHOLDS, {"1m": 1_000_000, "5m": 5_000_000})
        self.assertEqual(ponk.PONK_TIER_DISCOUNT_PERCENT, {"1m": 10, "5m": 20})
        self.assertEqual((ponk.ACTIVATION_FEE_HOLDER_BPS, ponk.ACTIVATION_FEE_HOLDER_5M_BPS), (90, 80))
        self.assertEqual((ponk.ACTIVATION_FEE_API_HOLDER_BPS, ponk.ACTIVATION_FEE_API_HOLDER_5M_BPS), (135, 120))
        self.assertEqual((ponk.EXIT_FEE_HOLDER_BPS, ponk.EXIT_FEE_HOLDER_5M_BPS), (90, 80))
        self.assertEqual((ponk.FARM_REWARD_FEE_HOLDER_BPS, ponk.FARM_REWARD_FEE_HOLDER_5M_BPS), (900, 800))

    def test_the_exit_fee_quote_carries_the_tier_on_a_wallet_session(self):
        c, o = session({
            "applies": True, "fee_bps": 80, "holds_ponk": True, "ponk_tier": "5m",
            "deployed": True, "mandate_covers": True, "statement": "An exit fee of 0.8% applies.",
        })
        q = c.exit_fee(AGENT)
        self.assertEqual((q.fee_bps, q.ponk_tier, q.holds_ponk), (80, "5m", True))
        self.assertEqual(o.calls[0]["url"], BASE + "/agents/" + AGENT + "/exit-fee")
        self.assertEqual(o.calls[0]["headers"]["Authorization"], "Bearer sess_tok")


class TestWalletSessionRoutes(unittest.TestCase):
    def test_a_key_alone_sends_nothing(self):
        c, o = client({})
        for call in (
            lambda: c.perp_sol_fundings(AGENT),
            lambda: c.perp_sol_payouts(AGENT),
            lambda: c.position_close_card(SIG),
            lambda: c.agent_exit_card(AGENT),
            lambda: c.exit_fee(AGENT),
            lambda: c.perp_sol_fund_prepare(AGENT, asset="SOL", amount="1"),
        ):
            with self.assertRaises(PonkError):
                call()
        self.assertEqual(o.calls, [])

    def test_the_session_is_sent_never_the_key(self):
        c, o = session([], api_key="ponk_live_test")
        c.perp_sol_payouts(AGENT)
        self.assertEqual(o.calls[0]["headers"]["Authorization"], "Bearer sess_tok")


class TestSolanaFunding(unittest.TestCase):
    QUOTE = {
        "fundingId": "0190a1b2-0000-7000-8000-000000000001",
        "transaction": "AQAB",
        "asset": "SOL",
        "amount": "2.5",
        "amountUsd": "400",
        "arrivesUsd": "398.2",
        "atLeastUsd": "394.21",
        "relayFeeUsd": "0.41",
        "timeEstimateSecs": 12,
        "route": "Relay: Solana to the agent's Hyperliquid perpetuals balance, as USDC",
        "networkFeeSol": "0.000065",
        "refundTo": "GYdJfRSH",
        "relayRequestId": "0xabc",
        "slippageBps": 100,
        "agentAccount": "0x" + "1" * 40,
        "expiresAt": "2026-12-07T10:00:00Z",
        "simulated": True,
    }

    def test_prepare_sends_the_asset_and_the_amount_as_typed(self):
        c, o = session(self.QUOTE)
        q = c.perp_sol_fund_prepare(AGENT, asset="SOL", amount=2.5)
        self.assertEqual(o.calls[0]["method"], "POST")
        self.assertEqual(o.calls[0]["url"], BASE + "/perp-agents/" + AGENT + "/fund/solana/prepare")
        self.assertEqual(o.calls[0]["body"], {"asset": "SOL", "amount": "2.5"})
        self.assertEqual((q.funding_id, q.arrives_usd, q.at_least_usd, q.simulated), (self.QUOTE["fundingId"], "398.2", "394.21", True))
        self.assertEqual(q.network_fee_sol, "0.000065")

    def test_submit_sends_the_signed_transaction_once(self):
        c, o = session({"fundingId": "f", "status": "submitted", "signature": "sig", "sentence": "Sent."})
        r = c.perp_sol_fund_submit(AGENT, funding_id="f", signed_transaction="BASE64")
        self.assertEqual(o.calls[0]["body"], {"fundingId": "f", "signedTransaction": "BASE64"})
        self.assertEqual(o.calls[0]["timeout"], c.fund_timeout)
        self.assertEqual(r.status, "submitted")

    def test_the_deposit_list(self):
        c, _ = session([{
            "id": "f", "asset": "USDC", "amount": "25", "arrivesUsd": "24.9", "atLeastUsd": "24.65",
            "status": "relay_unknown", "sentence": "s", "signature": "sig", "relayRequestId": "0xabc",
            "destinationTx": None, "wallet": "GYdJ", "outcomeUnknown": True,
            "links": {"solana": "https://solscan.io/tx/sig", "relay": "https://relay.link/transaction/0xabc", "delivery": None, "refund": None},
            "createdAt": "2026-12-07T09:00:00Z",
        }])
        rows = c.perp_sol_fundings(AGENT)
        self.assertTrue(rows[0].outcome_unknown)
        self.assertEqual(rows[0].links["relay"], "https://relay.link/transaction/0xabc")


PAYOUT = {
    "withdrawalId": "w1", "wallet": "GYdJ", "usdcAccount": "USDCacct", "amountUsd": "249",
    "mintedUsd": "249", "status": "delivered", "outcomeUnknown": False, "burnTx": "0xburn",
    "mintTx": "minttx", "sentence": "Delivered.", "createdAt": "2026-12-07T05:00:00Z",
}


class TestSolanaPayouts(unittest.TestCase):
    def test_the_payout_list(self):
        c, o = session([PAYOUT])
        rows = c.perp_sol_payouts(AGENT)
        self.assertEqual(o.calls[0]["url"], BASE + "/perp-agents/" + AGENT + "/payouts/solana")
        self.assertEqual((rows[0].status, rows[0].mint_tx, rows[0].minted_usd), ("delivered", "minttx", "249"))

    def test_the_ledger_withdrawal_carries_its_payout(self):
        led = PerpLedger.from_dict({
            "orders": [], "fills": [], "funding": [], "fees": [],
            "withdrawals": [
                {"status": "confirmed", "amountUsd": "249", "exitFeeUsd": "2.5", "destination": "0xdead",
                 "sentence": "s", "at": "t", "solanaPayout": PAYOUT},
                {"status": "confirmed", "amountUsd": "10", "exitFeeUsd": None, "destination": "0xbeef",
                 "sentence": "s", "at": "t", "solanaPayout": None},
            ],
        })
        self.assertEqual(led.withdrawals[0].solana_payout.usdc_account, "USDCacct")
        self.assertIsNone(led.withdrawals[1].solana_payout)


RULES = {
    "rules": [
        {"if": {"all": [{"metric": "position", "op": "eq", "value": "flat"}]},
         "then": {"action": "open", "side": "long", "size_usd": 200}},
    ],
    "guards": {"cooldown_secs": 900, "max_actions_per_day": 12},
}


class TestPerpRules(unittest.TestCase):
    def test_read(self):
        c, o = client({"enabled": False, "rules": None, "direction": "long", "maxPositionUsd": 1500.0})
        r = c.perp_agent_rules(AGENT)
        self.assertEqual(o.calls[0]["url"], BASE + "/v1/perp-agents/" + AGENT + "/rules")
        self.assertEqual((r.enabled, r.rules, r.max_position_usd), (False, None, 1500.0))

    def test_set_and_remove(self):
        c, o = client({"ok": True, "rules": RULES, "warnings": []})
        c.set_perp_agent_rules(AGENT, RULES)
        self.assertEqual((o.calls[0]["method"], o.calls[0]["body"]), ("PUT", {"rules": RULES}))
        c, o = client({"ok": True, "rules": None, "warnings": []})
        c.set_perp_agent_rules(AGENT, None)
        self.assertEqual(o.calls[0]["body"], {"rules": None})

    def test_validate(self):
        c, o = client({"ok": True, "config": RULES, "warnings": ["w"]})
        r = c.validate_custom_rules("perps", RULES, direction="both", max_position_usd=1000)
        self.assertEqual(o.calls[0]["body"], {"target": "perps", "config": RULES, "direction": "both", "maxPositionUsd": 1000})
        self.assertEqual(r.warnings, ["w"])
        with self.assertRaises(ValueError):
            c.validate_custom_rules("lp", RULES)

    def test_both_sides_only_with_rules(self):
        c, o = client({"ok": True})
        with self.assertRaises(ValueError):
            c.preview_perp_agent(coin="BTC", direction="both", leverage=3, capital_usd=500, stop_loss_pct=3)
        self.assertEqual(o.calls, [])
        c.preview_perp_agent(coin="BTC", direction="both", leverage=3, capital_usd=500, stop_loss_pct=3, rules=RULES)
        self.assertEqual(o.calls[0]["body"]["direction"], "both")
        self.assertEqual(o.calls[0]["body"]["rules"], RULES)

    def test_create_reads_rule_warnings(self):
        c, _ = client({"id": AGENT, "ruleWarnings": ["Rule 1 opens without a take profit."]})
        r = c.create_perp_agent(coin="BTC", direction="long", leverage=3, capital_usd=500, stop_loss_pct=3, rules=RULES)
        self.assertEqual(r.rule_warnings, ["Rule 1 opens without a take profit."])


class TestOrderRules(unittest.TestCase):
    RULE = {
        "id": "r1", "name": "buy the dip", "wallet": "GYdJ", "status": "active", "config": {"watch": "So111"},
        "fires": 0, "armed": True, "last_fired_at": None, "last_checked_at": None, "last_reason": None,
        "created_at": "2026-12-07T00:00:00Z",
        "links": [{"id": "l1", "fired_at": "t", "expires_at": "t2", "sign_url": "https://ponk.exchange/orders/sign?r=l1", "reason": "SOL is down 8%"}],
    }

    def test_list_create_update_delete(self):
        c, o = client({"enabled": True, "rules": [self.RULE]})
        rules = c.order_rules()
        self.assertEqual(rules.rules[0].links[0].sign_url, "https://ponk.exchange/orders/sign?r=l1")
        c, o = client(self.RULE)
        c.create_order_rule("buy the dip", {"watch": "So111"})
        self.assertEqual((o.calls[0]["method"], o.calls[0]["url"]), ("POST", BASE + "/v1/order-rules"))
        c, o = client(self.RULE)
        c.update_order_rule("r1", status="paused")
        self.assertEqual((o.calls[0]["method"], o.calls[0]["body"]), ("PUT", {"status": "paused"}))
        with self.assertRaises(ValueError):
            c.update_order_rule("r1", status="done")
        c, o = client({"ok": True})
        self.assertEqual(c.delete_order_rule("r1"), {"ok": True})
        self.assertEqual(o.calls[0]["method"], "DELETE")


class TestHedge(unittest.TestCase):
    def test_preview(self):
        c, o = client({
            "eligible": True, "coin": "SOL", "token": "SOL", "markPx": 150.0, "fundingHourly": 0.0000125,
            "fundingForShort": "income", "basis": "deposit", "hedgeSize": "3.33", "hedgeUsd": 499.5,
            "marginNeededUsd": 166.5, "capitalUsd": 249.75, "belowMinimum": False, "why": None,
        })
        p = c.hedge_preview(dex="meteora_dlmm", pool_address="POOL", capital_usd=1000, leverage=3)
        self.assertEqual(o.calls[0]["body"], {"dex": "meteora_dlmm", "poolAddress": "POOL", "capitalUsd": 1000, "leverage": 3})
        self.assertEqual((p.eligible, p.hedge_size, p.funding_for_short), (True, "3.33", "income"))

    def test_ineligible(self):
        c, _ = client({"eligible": False, "why": "Hedging is offered on Meteora DLMM, Orca and Raydium pools and on EVM pools."})
        self.assertFalse(c.hedge_preview(lp_agent_id=AGENT).eligible)

    def test_set_get_off(self):
        link = {"lpAgentId": AGENT, "perpAgentId": "p", "coin": "SOL", "volatileToken": "So111", "coinUnit": 1,
                "ratio": "1", "leverage": 3, "bandPct": "10", "minChangeUsd": "25", "cooldownSecs": 900,
                "practice": True, "enabled": True}
        c, o = client({"hedge": link, "created": True, "capitalUsd": 250.0, "next": "The practice hedge opens after the LP position does."})
        r = c.set_hedge(AGENT, enabled=True, band_pct=10)
        self.assertEqual((o.calls[0]["method"], o.calls[0]["body"]), ("PUT", {"enabled": True, "bandPct": 10}))
        self.assertEqual((r.created, r.hedge.band_pct), (True, "10"))
        c, o = client({"hedge": link, "exposure": {"volatileTokens": "3.3", "lpOpen": True}, "targetSize": "3.3",
                       "hedgeSize": "3.3", "netExposureTokens": "0", "netExposureUsd": 0.0,
                       "result": {"hedgePnlUsd": 1.2, "fundingUsd": None}, "perpStatus": "running",
                       "account": {}, "markPx": 150.0, "fundingHourly": None, "decision": None})
        h = c.hedge(AGENT)
        self.assertEqual((h.hedge.perp_agent_id, h.result["hedgePnlUsd"]), ("p", 1.2))
        c, o = client({"hedge": dict(link, enabled=False), "sentence": "Hedge off."})
        self.assertFalse(c.hedge_off(AGENT).hedge.enabled)
        self.assertEqual(o.calls[0]["method"], "DELETE")

    def test_switched_off_is_a_404(self):
        c, _ = client({"error": {"code": "not_found", "message": "not found"}}, status=404)
        with self.assertRaises(ponk.PonkNotFoundError):
            c.hedge(AGENT)


class TestCards(unittest.TestCase):
    def test_position_close_card(self):
        c, o = session({
            "signature": SIG, "dex": "orca", "position_address": "POS", "pool_address": "POOL",
            "pnl_usd": 12.5, "pnl_pct": 2.5, "capital_usd": 500.0, "value_usd": 512.5,
            "fees_usd": None, "il_usd": None, "closed_at": "2026-12-07T06:00:00Z",
        })
        card = c.position_close_card(SIG)
        self.assertEqual(o.calls[0]["url"], BASE + "/positions/close-card/" + SIG)
        self.assertEqual((card.pnl_usd, card.fees_usd), (12.5, None))

    def test_agent_exit_card(self):
        c, _ = session({
            "agent_id": AGENT, "pnl_usd": None, "pnl_pct": None, "fees_lifetime_usd": 3.1, "il_usd": None,
            "capital_usd": 100.0, "swap_fee_bps": 25, "bin_step": 10, "venue": "meteora_dlmm",
            "referral_code": None, "opened_at": None, "closed_at": "2026-12-07T06:00:00Z", "exit_signature": "sig",
        })
        card = c.agent_exit_card(AGENT)
        self.assertIsNone(card.pnl_usd)
        self.assertEqual(card.venue, "meteora_dlmm")


if __name__ == "__main__":
    unittest.main()
