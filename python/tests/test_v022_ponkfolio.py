"""0.22.0: the Ponkfolio wallet data plane and the Payments agent.

The wallet reads (`/dex/networks`, `/dex/portfolio`, `/dex/quote`,
`/dex/swap/prepare`, `/dex/swap/status`) and the Payments agent's API key
routes (`/v1/pay/agent`, `/v1/pay`, `/v1/pay/requests`). Payloads are the
files in `tests/fixtures/ponkfolio`, written field for field from the server
code that builds them: ponk-dex `routes/networks.rs` (`table`),
`routes/portfolio.rs` with `ponk_core_types::PortfolioReport` (camelCase),
`lifi.rs` (`map_quote`, `map_status`), `routes/lifi_swap.rs` (`prepare`,
`prepare_evm`, `status`), `ponk_core_types::Quote` and `PreparedSwap`, and
apps/api `routes/pay.rs` (`PayResult`, `PayAgentView`, `PayRequestView`).
Same stub-opener approach as test_client.py: no test opens a socket.
"""

from __future__ import annotations

import json
import os
import sys
import unittest
import urllib.parse

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import ponk  # noqa: E402
from ponk import (  # noqa: E402
    EVENT_KINDS,
    PayAgent,
    PayResult,
    PonkAPIError,
    PonkClient,
    PonkUnprocessableError,
    PreparedSwap,
    SwapQuote,
    SwapStatus,
    WalletPortfolio,
)
from tests.test_client import StubOpener  # noqa: E402

BASE = "https://example.test/api"
FIXTURES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures", "ponkfolio")
QID = "5f0c2b1e-8a3d-4c6e-9b7f-1a2b3c4d5e6f"
SOL = "GYdJRSHcQxmPDVxEoXgJh8FoM6qKyFv6YjZcDqsXWvbK"
EVM = "0x1111111111111111111111111111111111111111"
BTC = "bc1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh"


def fx(name):
    with open(os.path.join(FIXTURES, name)) as f:
        return json.load(f)


def keyed(payload, status=200):
    opener = StubOpener(payload, status)
    return PonkClient(api_key="ponk_live_test", session_token="sess_tok", base_url=BASE, opener=opener), opener


def query(call):
    return dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(call["url"]).query))


class TestVersion(unittest.TestCase):
    def test_version_is_0_22_0(self):
        self.assertEqual(ponk.__version__, "0.22.0")


class TestNetworks(unittest.TestCase):
    def test_networks_decode_and_go_without_any_credential(self):
        c, o = keyed(fx("networks.json"))
        nets = c.wallet_networks()
        self.assertEqual([n.id for n in nets], ["solana", "bitcoin", "base", "bsc", "arc"])
        by = {n.id: n for n in nets}
        self.assertEqual((by["base"].evm_chain_id, by["base"].router, by["base"].kind), (8453, "ponk", "evm"))
        self.assertEqual(by["bsc"].aliases, ["bnb", "56"])
        self.assertEqual(by["bsc"].router, "lifi")
        self.assertIsNone(by["bitcoin"].router)
        self.assertFalse(by["bitcoin"].same_chain_swap)
        self.assertEqual(by["bitcoin"].native_decimals, 8)
        self.assertIsNone(by["solana"].evm_chain_id)
        self.assertEqual(by["arc"].quote_gas_coin_as, "0x3600000000000000000000000000000000000000")
        self.assertTrue(all(n.portfolio and n.cross_chain for n in nets))
        call = o.calls[0]
        self.assertEqual((call["method"], call["url"]), ("GET", BASE + "/dex/networks"))
        self.assertNotIn("Authorization", call["headers"])


class TestPortfolio(unittest.TestCase):
    def test_portfolio_decodes_a_null_total_an_unsupported_chain_and_a_bitcoin_row(self):
        p = WalletPortfolio.from_dict(fx("portfolio.json")["data"])
        self.assertIsNone(p.total_usd)
        self.assertIsNone(p.claimable_fees_usd)
        self.assertEqual(p.by_chain, {"bsc": 150.25, "bitcoin": 135.0})
        self.assertEqual(p.by_protocol["wallet"], 285.25)
        usdc, bnb, btc = p.balances
        # An unpriced holding is None, never 0.
        self.assertIsNone(usdc.usd_value)
        self.assertEqual(usdc.amount, "12500000")
        self.assertEqual(str(usdc.token.to_decimal(usdc.amount)), "12.500000")
        self.assertEqual((usdc.token.logo_uri, usdc.token.tags), ("https://example.test/usdc.png", ["stable"]))
        self.assertIsNone(usdc.unconfirmed_sats)
        self.assertEqual((bnb.token.address, bnb.usd_value), ("native", 150.25))
        self.assertEqual((btc.chain, btc.amount, btc.unconfirmed_sats), ("bitcoin", "150000", "-20000"))
        self.assertEqual(btc.token.decimals, 8)
        self.assertEqual(p.chain_status("tron").status, "unsupported")
        self.assertIn("tron", p.chain_status("tron").reason)
        bsc = p.chain_status("bsc")
        self.assertEqual((bsc.status, bsc.unpriced_tokens_omitted), ("native_only", 3))
        self.assertIsNone(p.chain_status("solana").unpriced_tokens_omitted)
        self.assertIsNone(p.chain_status("ethereum"))

    def test_the_request_takes_strings_and_pairs_and_sends_no_key(self):
        c, o = keyed(fx("portfolio.json"))
        c.wallet_portfolio(["solana:" + SOL, ("bsc", EVM), " bitcoin : " + BTC])
        call = o.calls[0]
        self.assertTrue(call["url"].startswith(BASE + "/dex/portfolio?"))
        self.assertEqual(query(call), {"wallets": "solana:{0},bsc:{1},bitcoin:{2}".format(SOL, EVM, BTC)})
        self.assertNotIn("Authorization", call["headers"])

    def test_a_bad_wallet_list_sends_nothing(self):
        c, o = keyed({})
        for bad in ([], ["solana" + SOL], [("solana",)], ["solana:"], "solana:" + SOL, ["solana:a,bsc:b"]):
            with self.assertRaises((ValueError, TypeError)):
                c.wallet_portfolio(bad)
        with self.assertRaises(ValueError):
            c.wallet_portfolio(["solana:" + SOL] * 41)
        self.assertEqual(o.calls, [])


class TestQuote(unittest.TestCase):
    def test_a_lifi_cross_chain_quote_decodes(self):
        q = SwapQuote.from_dict(fx("quote_lifi.json")["data"])
        self.assertEqual((q.id, q.engine, q.chain, q.to_chain, q.cross_chain), (QID, "lifi", "solana", "base", True))
        self.assertEqual((q.token_in.symbol, q.token_out.chain), ("USDC", "base"))
        self.assertEqual((q.amount_in, q.best_index, q.ttl_ms, q.wallet_bound), ("100000000", 0, 60000, True))
        r = q.best()
        self.assertEqual((r.venue, r.label, r.amount_out, r.min_amount_out), ("LI.FI", "Mayan", "99412000", "98914940"))
        self.assertIsNone(r.price_impact_bps)
        self.assertIsNone(r.platform_fee)
        self.assertEqual(r.hops[0].portion_bps, 10000)
        self.assertEqual((r.fee.gas_units, r.fee.network_fee_usd), ("~250000", 0.02))
        self.assertEqual((r.lifi.bridge, r.lifi.execution_duration_sec, r.lifi.ponk_fee_bps), ("Mayan", 45.0, 20))
        self.assertEqual([f.included for f in r.lifi.fees], [True, False])
        self.assertIsNone(r.lifi.fees[1].percentage)
        self.assertEqual(q.raw_json["walletBound"], True)

    def test_a_ponk_router_quote_has_no_engine(self):
        q = SwapQuote.from_dict(fx("quote_ponk.json")["data"])
        self.assertIsNone(q.engine)
        self.assertIsNone(q.to_chain)
        self.assertEqual(len(q.routes), 2)
        self.assertEqual(q.best().platform_fee.bps, 20)
        self.assertEqual(q.best().raw, {"inAmount": "1000000000"})
        self.assertIsNone(q.routes[1].fee.network_fee_usd)
        self.assertIsNone(q.routes[1].platform_fee)
        self.assertIsNone(SwapQuote.from_dict({"routes": [], "bestIndex": 0}).best())

    def test_the_quote_query_and_no_key(self):
        c, o = keyed(fx("quote_lifi.json"))
        c.swap_quote("solana", "EPjF", "0x8335", 100000000, slippage_bps=50, to_chain="base", wallet=SOL, to_address=EVM)
        call = o.calls[0]
        self.assertTrue(call["url"].startswith(BASE + "/dex/quote?"))
        self.assertEqual(
            query(call),
            {"chain": "solana", "tokenIn": "EPjF", "tokenOut": "0x8335", "amountIn": "100000000",
             "slippageBps": "50", "toChain": "base", "wallet": SOL, "toAddress": EVM},
        )
        self.assertNotIn("Authorization", call["headers"])
        c.swap_quote("solana", "native", "EPjF", "1000")
        self.assertEqual(query(o.calls[1]), {"chain": "solana", "tokenIn": "native", "tokenOut": "EPjF", "amountIn": "1000"})

    def test_an_amount_that_is_not_base_units_sends_nothing(self):
        c, o = keyed({})
        for bad in ("1.5", "-1", "", True, 1.5):
            with self.assertRaises(ValueError):
                c.swap_quote("solana", "a", "b", bad)
        self.assertEqual(o.calls, [])

    def test_a_dex_error_keeps_its_code_and_details(self):
        c, _ = keyed({"error": {"code": "no_route", "message": "No route for this pair at this amount. Try another amount.",
                                "details": {"source": "lifi", "lifiMessage": "none"}}}, status=422)
        with self.assertRaises(PonkUnprocessableError) as cm:
            c.swap_quote("bsc", "native", "0xabc", "1")
        self.assertEqual(cm.exception.code, "no_route")
        self.assertEqual(cm.exception.details, {"source": "lifi", "lifiMessage": "none"})

    def test_an_expired_quote_is_410(self):
        c, _ = keyed({"error": {"code": "quote_expired", "message": "quote has expired; fetch a new quote"}}, status=410)
        with self.assertRaises(PonkAPIError) as cm:
            c.prepare_swap(QID, SOL)
        self.assertEqual((cm.exception.status, cm.exception.code), (410, "quote_expired"))
        self.assertIsNone(cm.exception.details)


class TestPrepare(unittest.TestCase):
    def test_each_kind_decodes(self):
        s = PreparedSwap.from_dict(fx("prepare_solana.json")["data"])
        self.assertEqual((s.kind, s.transaction_base64, s.last_valid_block_height), ("solana", "AQABAgME", 312000123))
        self.assertIsNone(s.simulation)
        self.assertIsNone(s.lifi)
        self.assertEqual(s.steps, [])

        e = PreparedSwap.from_dict(fx("prepare_evm_lifi.json")["data"])
        self.assertEqual(e.kind, "evm")
        self.assertEqual([x.step_type for x in e.steps], ["approval", "swap"])
        self.assertEqual((e.steps[0].gas_limit, e.steps[0].chain_id_num, e.steps[0].value), ("66000", 8453, "0"))
        self.assertIsNone(e.steps[1].gas_limit)
        self.assertEqual(e.simulation.status, "skipped")
        self.assertEqual((e.lifi.quote_id, e.lifi.cross_chain, e.lifi.min_amount_out), (QID, True, "98914940"))
        self.assertTrue(e.lifi.status_path.startswith("/api/dex/swap/status?quoteId="))

        sl = PreparedSwap.from_dict(fx("prepare_solana_lifi.json")["data"])
        self.assertEqual((sl.kind, sl.simulation.status, sl.lifi.from_chain), ("solana", "ok", "solana"))
        self.assertIsNone(sl.last_valid_block_height)
        self.assertEqual(sl.simulation.logs, ["Program log: ok"])

        b = PreparedSwap.from_dict(fx("prepare_bitcoin.json")["data"])
        self.assertEqual((b.kind, b.psbt_hex, b.value_sats), ("bitcoin", "70736274ff01", "150000"))
        self.assertTrue(b.to.startswith("bc1q"))
        self.assertIsNone(b.transaction_base64)

    def test_the_prepare_body_and_no_key(self):
        c, o = keyed(fx("prepare_evm_lifi.json"))
        c.prepare_swap(QID, EVM, route_index=0, priority="high", unlimited_approval=False, to_address=SOL)
        call = o.calls[0]
        self.assertEqual((call["method"], call["url"]), ("POST", BASE + "/dex/swap/prepare"))
        self.assertEqual(
            call["body"],
            {"quoteId": QID, "wallet": EVM, "routeIndex": 0, "priority": "high", "unlimitedApproval": False, "toAddress": SOL},
        )
        self.assertNotIn("Authorization", call["headers"])
        c.prepare_swap(QID, EVM)
        self.assertEqual(o.calls[1]["body"], {"quoteId": QID, "wallet": EVM})

    def test_a_bad_prepare_sends_nothing(self):
        c, o = keyed({})
        with self.assertRaises(ValueError):
            c.prepare_swap("", EVM)
        with self.assertRaises(ValueError):
            c.prepare_swap(QID, EVM, priority="turbo")
        self.assertEqual(o.calls, [])

    def test_a_risk_refusal_carries_the_typed_simulation(self):
        c, _ = keyed({"error": {"code": "risk_rejected", "message": "Add SOL for network fees",
                                "details": {"checks": [], "simulation": {"status": "failed", "detail": "Add SOL for network fees", "logs": [], "reason": "no_sol_for_fees"}}}},
                     status=422)
        with self.assertRaises(PonkUnprocessableError) as cm:
            c.prepare_swap(QID, SOL)
        self.assertEqual(cm.exception.details["simulation"]["reason"], "no_sol_for_fees")


class TestStatus(unittest.TestCase):
    def test_status_decodes(self):
        s = SwapStatus.from_dict(fx("status_done.json")["data"])
        self.assertEqual((s.state, s.lifi_status, s.substatus, s.tool), ("done", "DONE", "COMPLETED", "across"))
        self.assertTrue(s.is_final())
        self.assertEqual((s.sending.chain, s.receiving.chain, s.receiving.amount_decimal), ("base", "arbitrum", "99.412"))
        self.assertTrue(s.cross_chain)
        self.assertIsNone(s.message)
        p = SwapStatus.from_dict(fx("status_pending.json")["data"])
        self.assertEqual((p.state, p.message), ("pending", "Not seen by LI.FI yet"))
        self.assertFalse(p.is_final())
        self.assertIsNone(p.receiving.chain)
        self.assertTrue(p.sending.tx_hash.startswith("0xab"))

    def test_the_status_query_and_no_key(self):
        c, o = keyed(fx("status_done.json"))
        c.swap_status(QID, "0x" + "ab" * 32)
        call = o.calls[0]
        self.assertTrue(call["url"].startswith(BASE + "/dex/swap/status?"))
        self.assertEqual(query(call), {"quoteId": QID, "hash": "0x" + "ab" * 32})
        self.assertNotIn("Authorization", call["headers"])
        with self.assertRaises(ValueError):
            c.swap_status(QID, "")
        self.assertEqual(len(o.calls), 1)

    def test_a_body_without_the_envelope_is_an_error(self):
        c, _ = keyed({"state": "done"})
        with self.assertRaises(ponk.PonkError):
            c.swap_status(QID, "0x" + "ab" * 32)


class TestPaymentsAgent(unittest.TestCase):
    def test_the_agent_decodes_with_the_key(self):
        c, o = keyed(fx("pay_agent.json"))
        a = c.payments_agent()
        self.assertIsInstance(a, PayAgent)
        self.assertEqual((a.status, a.pending_count, a.budget_left_usd), ("active", 1, 187.7))
        self.assertEqual(a.wallets.base, "0x3333333333333333333333333333333333333333")
        self.assertEqual(a.balances.solana, {"usdc": 42.5, "sol": 0.012})
        self.assertIsNone(a.balances.base["eth"])
        m = a.mandate
        self.assertEqual((m.per_payment_cap_usd, m.monthly_budget_usd, m.expired), (25.0, 200.0, False))
        self.assertEqual([p.kind for p in m.payees], ["origin", "address"])
        self.assertEqual(m.chains, ["solana", "base"])
        self.assertIsNone(m.withdrawal["base"])
        call = o.calls[0]
        self.assertEqual((call["method"], call["url"]), ("GET", BASE + "/v1/pay/agent"))
        self.assertEqual(call["headers"]["Authorization"], "Bearer ponk_live_test")

    def test_no_agent_is_none(self):
        c, _ = keyed({"agent": None})
        self.assertIsNone(c.payments_agent())


class TestPay(unittest.TestCase):
    def test_paid_pending_and_refused_answers(self):
        paid = PayResult.from_dict(fx("pay_paid.json"))
        self.assertTrue(paid.is_paid())
        self.assertEqual((paid.response.status, paid.response.content_type), (200, "application/json"))
        self.assertEqual(paid.response.body, '{"temp":21}')
        pending = PayResult.from_dict(fx("pay_pending.json"))
        self.assertTrue(pending.needs_approval())
        self.assertEqual((pending.approval_reason, pending.amount_usd), ("over_cap", 250.0))
        self.assertIsNone(pending.signature)
        self.assertIsNone(pending.response)
        refused = PayResult.from_dict(fx("pay_refused.json"))
        self.assertEqual((refused.status, refused.reason), ("refused", "The Payments agent is paused."))
        self.assertFalse(refused.is_paid() or refused.needs_approval() or refused.is_unknown())

    def test_without_confirm_true_nothing_is_sent(self):
        c, o = keyed(fx("pay_paid.json"))
        for confirm in (False, None, 1, "true", "yes"):
            with self.assertRaises(ValueError):
                c.pay(confirm=confirm, to=SOL, amount_usd=1.0)
        with self.assertRaises(TypeError):
            c.pay(to=SOL, amount_usd=1.0)  # type: ignore[call-arg]
        self.assertEqual(o.calls, [])

    def test_a_malformed_payment_sends_nothing(self):
        c, o = keyed(fx("pay_paid.json"))
        bad = [
            dict(url="http://api.example.com/x"),
            dict(url="https://api.example.com/x", to=SOL),
            dict(url="https://api.example.com/x", method="PUT"),
            dict(to=SOL),
            dict(amount_usd=1.0),
            dict(to=SOL, amount_usd=0),
            dict(to=SOL, amount_usd=-2),
            dict(to="not-an-address", amount_usd=1.0),
            dict(to=SOL, amount_usd=1.0, chain="base"),
            dict(to=EVM, amount_usd=1.0, chain="solana"),
            dict(to=SOL, amount_usd=1.0, method="POST"),
            dict(to=SOL, amount_usd=1.0, idempotency_key=""),
            dict(to=SOL, amount_usd=1.0, idempotency_key="k" * 129),
        ]
        for kwargs in bad:
            with self.assertRaises(ValueError, msg=repr(kwargs)):
                c.pay(confirm=True, **kwargs)
        self.assertEqual(o.calls, [])

    def test_an_address_payment_infers_the_chain(self):
        c, o = keyed(fx("pay_pending.json"))
        r = c.pay(confirm=True, to=SOL, amount_usd=250, label="Vercel", idempotency_key="inv-42")
        self.assertTrue(r.needs_approval())
        call = o.calls[0]
        self.assertEqual((call["method"], call["url"]), ("POST", BASE + "/v1/pay"))
        self.assertEqual(call["body"], {"to": SOL, "chain": "solana", "amountUsd": 250, "label": "Vercel", "idempotencyKey": "inv-42"})
        self.assertEqual(call["headers"]["Authorization"], "Bearer ponk_live_test")
        self.assertEqual(call["timeout"], c.fund_timeout)
        c.pay(confirm=True, to=EVM, amount_usd=1.5)
        self.assertEqual(o.calls[1]["body"], {"to": EVM, "chain": "base", "amountUsd": 1.5})

    def test_an_x402_payment_sends_the_url(self):
        c, o = keyed(fx("pay_paid.json"))
        c.pay(confirm=True, url="https://api.example.com/weather", method="post", body='{"q":1}')
        self.assertEqual(o.calls[0]["body"], {"url": "https://api.example.com/weather", "method": "POST", "body": '{"q":1}'})
        c.pay(confirm=True, url="https://api.example.com/weather")
        self.assertEqual(o.calls[1]["body"], {"url": "https://api.example.com/weather"})


class TestPayments(unittest.TestCase):
    def test_list_payments_reads_items(self):
        c, o = keyed(fx("payments.json"))
        rows = c.list_payments(status="pending_approval", limit=10)
        self.assertEqual([r.status for r in rows], ["pending_approval", "paid"])
        pending, paid = rows
        self.assertEqual((pending.cap_usd, pending.network_fee.symbol, pending.fee_usd), (25.0, "SOL", 1.25))
        self.assertTrue(pending.approval_message.startswith("Approve payment"))
        self.assertIsNone(pending.decided_at)
        self.assertEqual((paid.source, paid.origin, paid.network_fee.amount), ("x402", "https://api.example.com", 0.0))
        self.assertIsNone(paid.approval_message)
        call = o.calls[0]
        self.assertTrue(call["url"].startswith(BASE + "/v1/pay/requests?"))
        self.assertEqual(query(call), {"status": "pending_approval", "limit": "10"})
        c.list_payments()
        self.assertEqual(query(o.calls[1]), {"limit": "50"})

    def test_an_empty_log(self):
        c, _ = keyed({"items": []})
        self.assertEqual(c.list_payments(), [])

    def test_get_payment(self):
        c, o = keyed(fx("payment.json"))
        p = c.get_payment("0193b2c4-1111-7aaa-8bbb-000000000001")
        self.assertEqual((p.status, p.explorer_url[:20]), ("paid", "https://basescan.org"))
        self.assertEqual(o.calls[0]["url"], BASE + "/v1/pay/requests/0193b2c4-1111-7aaa-8bbb-000000000001")
        c.get_payment("a/b")
        self.assertEqual(o.calls[1]["url"], BASE + "/v1/pay/requests/a%2Fb")

    def test_no_method_approves_declines_sets_limits_or_withdraws(self):
        for name in dir(PonkClient):
            if "pay" in name or "payment" in name:
                for verb in ("approve", "decline", "withdraw", "limit", "mandate"):
                    self.assertNotIn(verb, name)


class TestWebhookKinds(unittest.TestCase):
    def test_the_payment_kinds_are_listed(self):
        for k in ("payment_approval", "payment_paid", "payment_refused"):
            self.assertIn(k, EVENT_KINDS)
        self.assertEqual(len(EVENT_KINDS), len(set(EVENT_KINDS)))


if __name__ == "__main__":
    unittest.main()
