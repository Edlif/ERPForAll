# SPDX-License-Identifier: MIT OR Apache-2.0
import importlib.util
from pathlib import Path
import unittest

path = Path(__file__).resolve().parents[1] / "benchmark-mcp.py"
spec = importlib.util.spec_from_file_location("benchmark_mcp", path)
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)


class BenchmarkTests(unittest.TestCase):
    def test_incomplete_rows_or_merged_groups_are_rejected(self):
        records = [{"name": f"{bench.PREFIX}{i:04}", "city": bench.CITIES[i % 2]} for i in range(1, 11)]
        for side, key in (("odoo", "records"), ("erp", "data")):
            with self.subTest(side=side):
                self.assertTrue(bench.validate(side, "search_read", {key: records}))
                self.assertFalse(bench.validate(side, "search_read", {key: records[:-1]}))
        self.assertFalse(bench.validate("odoo", "group_count", {
            "result": [{"city": bench.CITIES[0], "__count": bench.SIZE}]
        }))
        self.assertFalse(bench.validate("erp", "count", {"data": bench.SIZE - 1}))

    def test_latency_percentiles_and_serial_throughput(self):
        report = bench.stats([(float(i), 1) for i in range(1, 21)])
        self.assertEqual(report["medianMs"], 10.5)
        self.assertEqual(report["p95Ms"], 19)
        self.assertEqual(report["mcpRequests"], 20)
        self.assertEqual(report["serialOpsPerSecond"], 95.24)

    def test_fixture_keys_stay_on_loopback(self):
        self.assertEqual(bench.address("http://127.0.0.1:10001/erp/mcp").port, 10001)
        for url in ("https://example.org/mcp", "http://user@127.0.0.1:10001/mcp",
                    "http://127.0.0.1:10001/mcp?redirect=external"):
            with self.subTest(url=url), self.assertRaises(ValueError):
                bench.address(url)

    def test_reference_grouping_uses_exact_read_method(self):
        name, args = bench.tool_request("odoo", "group_count", "fixture")
        self.assertEqual(name, "odoo_execute")
        self.assertEqual(args["method"], "formatted_read_group")
        self.assertEqual(args["kwargs"]["aggregates"], ["__count"])


if __name__ == "__main__":
    unittest.main()
