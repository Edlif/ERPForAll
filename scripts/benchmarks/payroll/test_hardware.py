"""Check CPU time units and child-process memory accounting without a database."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import unittest


@unittest.skipUnless(sys.platform == "darwin", "macOS process resource counters")
class HardwareTest(unittest.TestCase):
    def test_cpu_seconds_and_worker_memory(self):
        worker = "import sys; data = bytearray(40 * 1024**2); print('ready', flush=True); sys.stdin.read()"
        parent = (
            "import subprocess, sys; "
            "p = subprocess.Popen([sys.executable, '-c', sys.argv[1]], stdin=subprocess.PIPE); "
            "sys.stdin.read(); p.communicate()"
        )
        with subprocess.Popen([sys.executable, "-c", parent, worker], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True) as database:
            try:
                self.assertEqual(database.stdout.readline().strip(), "ready")
                command = [sys.executable, str(Path(__file__).with_name("hardware.py")),
                           str(os.getpid()), str(database.pid)]
                with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as monitor:
                    try:
                        self.assertEqual(monitor.stdout.readline().strip(), "ready")
                        start = time.process_time()
                        while time.process_time() - start < 0.3:
                            pass
                        expected = time.process_time() - start
                    finally:
                        output, _ = monitor.communicate("\n", timeout=10)
                self.assertEqual(monitor.returncode, 0)
                counters = json.loads(output)
                self.assertAlmostEqual(counters["app"]["cpu_seconds"], expected, delta=0.035)
                self.assertGreater(counters["postgres"]["peak_footprint_bytes"], 40 * 1024**2)
                self.assertGreater(counters["observations"], 1)
            finally:
                database.communicate("\n", timeout=10)


if __name__ == "__main__":
    unittest.main()
