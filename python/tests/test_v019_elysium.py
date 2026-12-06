"""0.19.0: Elysium (Kinetiq's L2 settling to HyperEVM, chain id 99901, gas in HYPE)."""

import unittest

import ponk
from ponk import evm


class ElysiumTest(unittest.TestCase):
    def test_version(self):
        self.assertGreaterEqual(tuple(int(x) for x in ponk.__version__.split(".")), (0, 19, 0))

    def test_chain_tables(self):
        self.assertIn("elysium", evm.CHAINS)
        self.assertEqual(evm.EVM_CHAIN_IDS["elysium"], 99901)
        self.assertIn("elysium", evm.EVM_CHAINS)
        self.assertEqual(evm.NATIVE_SYMBOL["elysium"], "HYPE")

    def test_uniswap_runs_on_elysium(self):
        for v in ("uniswap_v2", "uniswap_v3", "uniswap_v4"):
            self.assertIn("elysium", evm.EVM_VENUES[v])
        self.assertIn("elysium", evm.SHAPE_VENUES["uniswap_v3"])
        self.assertIn("elysium", evm.SHAPE_VENUES["uniswap_v4"])
        self.assertNotIn("elysium", evm.EVM_VENUES["pancakeswap_v3"])


if __name__ == "__main__":
    unittest.main()
