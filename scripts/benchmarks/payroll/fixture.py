"""Shared deterministic monthly payroll and result checks for both benchmark drivers."""
import hashlib
import json
import math
import os
import re
import statistics
from decimal import Decimal

COUNT = int(os.environ.get("PAYROLL_BENCH_COUNT", "1000"))
REPEATS = int(os.environ.get("PAYROLL_BENCH_REPEATS", "5"))
TAG = os.environ.get("PAYROLL_BENCH_TAG", "baseline")
if not re.fullmatch("[a-zA-Z0-9_-]{1,30}", TAG) or not 1 <= COUNT <= 10000 or not 1 <= REPEATS <= 100:
    raise ValueError("Invalid payroll benchmark parameters")
PREFIX = f"PAYBENCH-{TAG}-"
START, END = "2025-01-01", "2025-01-31"


def salary(i):
    return 4_000_000 + 100 * i


def rules():
    yield "BASIC", "wage", 0
    for i in range(1, 24):
        yield f"FIX{i:02}", "fixed", i * (100 if i % 4 else -100)
    for i in range(1, 6):
        yield f"PCT{i:02}", "percent", i
    yield "NET", "net", 0


def expected(i):
    wage = salary(i)
    amounts = {}
    for code, kind, arg in rules():
        amounts[code] = (wage if kind == "wage" else arg if kind == "fixed"
                         else sum(amounts.values()) if kind == "net" else wage * arg // 100)
    return amounts


def verify(lines, nets=None):
    """Check every persisted line, its employee assignment, every net, and digest."""
    actual = {}
    for employee, code, amount in lines:
        key = (employee, code)
        if key in actual:
            raise ValueError(f"Duplicate payroll output {key}")
        actual[key] = Decimal(str(amount))
    if len(actual) != COUNT * 30:
        raise ValueError(f"Expected {COUNT * 30} persisted lines, got {len(actual)}")
    digest = hashlib.sha256()
    for i in range(COUNT):
        net = 0
        for code, amount in expected(i).items():
            if actual.get((i, code)) != amount:
                raise ValueError(f"Incorrect payroll result for employee {i}, component {code}")
            if code != "NET":
                net += amount
            digest.update(f"{i},{code},{amount}\n".encode("ascii"))
        if nets is not None and Decimal(str(nets[i])) != net:
            raise ValueError(f"Incorrect net salary for employee {i}")
    return digest.hexdigest()


def report(system, samples):
    durations = sorted(x["seconds"] for x in samples)
    output = {"engine": system, "employees": COUNT, "rules_per_employee": 30, "samples": samples,
              "median_seconds": statistics.median(durations),
              "p95_seconds": durations[math.ceil(len(durations) * 0.95) - 1]}
    print("PAYROLL_BENCH " + json.dumps(output), flush=True)
    if out := os.environ.get("PAYROLL_BENCH_OUTPUT"):
        with open(out, "w", encoding="utf-8") as stream:
            json.dump(output, stream, indent=2)
            stream.write("\n")
