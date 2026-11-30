#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Compare five authenticated, validated reads on disposable loopback MCP servers."""
import argparse
import contextlib
import hashlib
import http.client
import json
import math
import os
import platform
import re
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import tomllib
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import urlsplit

MODEL = "res.partner"
PREFIX = "MCP comparison "
SIZE = 256
DOMAIN = [["name", "like", PREFIX]]
CITIES = ("Benchmark North", "Benchmark South")
CASES = ("find_model", "describe_model", "search_read", "count", "group_count")
VERSION = "2025-11-25"


def ensure(condition, message):
    if not condition:
        raise ValueError(message)


def address(url):
    parsed = urlsplit(url)
    ensure(parsed.scheme == "http" and parsed.hostname == "127.0.0.1" and
           parsed.port and not (parsed.username or parsed.password or parsed.query or parsed.fragment),
           "Only disposable loopback endpoints are supported.")
    return parsed


def http_json(url, body, headers=None):
    parts = address(url)
    with contextlib.closing(http.client.HTTPConnection(parts.hostname, parts.port, timeout=30)) as conn:
        conn.request("POST", parts.path, json.dumps(body), {"Content-Type": "application/json", **(headers or {})})
        reply = conn.getresponse()
        ensure(reply.status == 200, f"Fixture request to {parts.path} failed with HTTP {reply.status}.")
        return json.loads(reply.read())


class Session:
    def __init__(self, endpoint, token):
        url = address(endpoint)
        self.conn = http.client.HTTPConnection(url.hostname, url.port, timeout=30)
        self.path = url.path
        self.headers = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream",
                        "Authorization": "Bearer " + token}
        self.calls = 0

    def request(self, method, params, notify=False):
        message = {"jsonrpc": "2.0", "method": method, "params": params}
        self.calls += 1
        if not notify:
            message["id"] = self.calls
        self.conn.request("POST", self.path, json.dumps(message), self.headers)
        response = self.conn.getresponse()
        if response.getheader("MCP-Session-Id"):
            self.headers["MCP-Session-Id"] = response.getheader("MCP-Session-Id")
        raw = response.read()
        if notify:
            ensure(response.status in (200, 202, 204), "Initialization notification was rejected.")
            return None
        ensure(response.status == 200, f"{method} failed with HTTP {response.status}.")
        if response.getheader("Content-Type", "").startswith("text/event-stream"):
            frames = raw.decode().replace("\r\n", "\n").split("\n\n")
            replies = [json.loads("\n".join(line[5:].lstrip(" ") for line in frame.splitlines()
                                            if line.startswith("data:")))
                       for frame in frames if any(line.startswith("data:") for line in frame.splitlines())]
            matching = [entry for entry in replies if entry.get("id") == self.calls]
            ensure(len(matching) == 1, "Expected exactly one matching MCP stream response.")
            result = matching[0]
        else:
            result = json.loads(raw)
        ensure(result.get("id") == self.calls and "result" in result, f"{method} returned a protocol error.")
        return result["result"]

    def initialize(self):
        hello = self.request("initialize", {"protocolVersion": VERSION, "capabilities": {},
                                            "clientInfo": {"name": "erpforall-benchmark", "version": "1"}})
        ensure(hello["protocolVersion"] == VERSION, "Protocol versions do not match.")
        self.headers["MCP-Protocol-Version"] = VERSION
        self.request("notifications/initialized", {}, notify=True)
        return hello["serverInfo"]

    def close(self):
        try:
            if "MCP-Session-Id" in self.headers:
                self.conn.request("DELETE", self.path, headers=self.headers)
                self.conn.getresponse().read()
        finally:
            self.conn.close()

    def call(self, name, arguments):
        result = self.request("tools/call", {"name": name, "arguments": arguments})
        ensure(not result.get("isError"), f"{name} returned a tool error.")
        data = result.get("structuredContent")
        if data is None:
            data = json.loads(result["content"][0]["text"])
        ensure(not (isinstance(data, dict) and "error" in data), f"{name} returned an application error.")
        return data


def tool_request(side, case, instance):
    group = {"domain": DOMAIN, "groupby": ["city"], "aggregates": ["__count"], "limit": 10}
    search = {"domain": DOMAIN, "fields": ["name", "city"], "order": "name asc", "limit": 10}
    if side == "erp":
        return {
            "find_model": ("erp_find_models", {"query": MODEL, "limit": 10}),
            "describe_model": ("erp_describe_model", {"model": MODEL}),
            "search_read": ("erp_search_read", {"model": MODEL, **search}),
            "count": ("erp_search_count", {"model": MODEL, "domain": DOMAIN}),
            "group_count": ("erp_read_group", {"model": MODEL, **group}),
        }[case]
    name, args = {
        "find_model": ("odoo_list_models", {"domain": [["model", "like", MODEL]], "limit": 10}),
        "describe_model": ("odoo_get_model_metadata", {"model": MODEL}),
        "search_read": ("odoo_search_read", {"model": MODEL, **search}),
        "count": ("odoo_count", {"model": MODEL, "domain": DOMAIN}),
        "group_count": ("odoo_execute", {"model": MODEL, "method": "formatted_read_group", "kwargs": group}),
    }[case]
    return name, {"instance": instance, **args}


def model_description(side, reply):
    return reply.get("data", reply) if side == "erp" else reply["model"]


def validate(side, case, reply):
    data = reply.get("data", reply) if side == "erp" else reply
    if case == "find_model":
        return MODEL in [row.get("model", row.get("name")) for row in data["models"]]
    if case == "describe_model":
        model = model_description(side, reply)
        return model.get("model", model.get("name")) == MODEL and {"name", "city"} <= set(model["fields"])
    if case == "count":
        return (data if side == "erp" else data["count"]) == SIZE
    if case == "search_read":
        rows = data if side == "erp" else data["records"]
        return [(r["name"], r["city"]) for r in rows] == [
            (f"{PREFIX}{i:04}", CITIES[i % 2]) for i in range(1, 11)]
    rows = data if side == "erp" else data["result"]
    return len(rows) == 2 and {r["city"]: r["__count"] for r in rows} == {city: SIZE // 2 for city in CITIES}


def verify_fixture(session, side, instance):
    expected = [(f"{PREFIX}{i:04}", CITIES[i % 2]) for i in range(1, SIZE + 1)]
    rows = []
    for offset in range(0, SIZE, 32):
        name, args = tool_request(side, "search_read", instance)
        args.update({"limit": 32, "offset": offset})
        reply = session.call(name, args)
        batch = reply["data"] if side == "erp" else reply["records"]
        rows.extend((r["name"], r["city"]) for r in batch)
    ensure(rows == expected, f"Full {side} fixture differs from the canonical cohort.")
    return hashlib.sha256("".join(f"{name}|{city}\n" for name, city in rows).encode()).hexdigest()


def measure(sessions, trials, config, samples, first_trial=0):
    for trial in range(first_trial, first_trial + trials):
        for index, case in enumerate(CASES):
            for side in (("erp", "odoo") if (index + trial) % 2 == 0 else ("odoo", "erp")):
                name, args = tool_request(side, case, config["odoo"]["instance"])
                client = sessions[side]
                start_calls = client.calls
                start = time.perf_counter_ns()
                reply = client.call(name, args)
                milliseconds = (time.perf_counter_ns() - start) / 1_000_000
                ensure(validate(side, case, reply), f"Unexpected {side} fixture result for {case}.")
                samples[side][case].append((milliseconds, client.calls - start_calls))


def stats(entries):
    times = [ms for ms, _ in entries]
    return {"trials": len(times), "medianMs": round(statistics.median(times), 3),
            "p95Ms": round(sorted(times)[math.ceil(.95 * len(times)) - 1], 3),
            "serialOpsPerSecond": round(1000 * len(times) / sum(times), 2),
            "mcpRequests": sum(requests for _, requests in entries),
            "samplesMs": [round(ms, 3) for ms in times]}


@contextlib.contextmanager
def fixture_key(fixture):
    ensure(re.fullmatch(r"erpforall_test_[0-9]+_[0-9]+_[0-9]+", fixture["database"]),
           "SDK provisioning requires a disposable testkit database.")
    origin = f"http://127.0.0.1:{int(fixture['port'])}"
    def rpc(cookie, model, method, arguments):
        return http_json(f"{origin}/erp/json/2/{model}/{method}", arguments,
                         {"Cookie": cookie, "Sec-Fetch-Site": "same-origin", "Origin": origin})

    ensure(rpc(fixture["reviewer"], MODEL, "search_count", {"domain": DOMAIN}) == 0, "Fixture already seeded.")
    for offset in range(1, SIZE + 1, 32):
        vals = [{"name": f"{PREFIX}{i:04}", "city": CITIES[i % 2], "company_id": fixture["company"]}
                for i in range(offset, offset + 32)]
        ids = rpc(fixture["reviewer"], MODEL, "create", {"vals_list": vals})
        ensure(len(ids) == len(vals), "Incomplete fixture seed.")
    result = http_json(origin + "/erp/session/api-key",
                       {"db": fixture["database"], "login": fixture["login"], "password": fixture["password"],
                        "device_name": "Disposable MCP benchmark", "audience": "mcp",
                        "mcp_access": {"read_only": True}})
    try:
        yield result["api_key"]
    finally:
        ensure(rpc(fixture["owner"], "res.users.apikeys", "revoke", {"key": result["api_key"]}),
               "Could not revoke fixture key.")


@contextlib.contextmanager
def fresh_erp(fixture):
    config = Path(fixture["server_config"])
    template = config.read_text()
    settings = tomllib.loads(template)
    ensure(settings["database"] == fixture["database"] and
           settings["bind"] == f"127.0.0.1:{int(fixture['port'])}", "Unexpected SDK server configuration.")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    bind = f"127.0.0.1:{port}"
    with tempfile.NamedTemporaryFile(dir=config.parent, suffix=".toml", mode="w") as tmp:
        tmp.write(template.replace(settings["bind"], bind))
        tmp.flush()
        with subprocess.Popen([fixture["server_binary"], "server", "--config", tmp.name],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as proc:
            try:
                until = time.monotonic() + 90
                while time.monotonic() < until:
                    ensure(proc.poll() is None, "Cold benchmark ERP process exited at startup.")
                    try:
                        with contextlib.closing(http.client.HTTPConnection("127.0.0.1", port, timeout=2)) as conn:
                            conn.request("GET", "/erp/health/ready")
                            if conn.getresponse().status == 200:
                                break
                    except OSError:
                        pass
                    time.sleep(.2)
                else:
                    raise TimeoutError("Cold benchmark ERP process did not become ready.")
                yield f"http://{bind}/erp/mcp"
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()


def run(config, fixture):
    def empty():
        return {side: {case: [] for case in CASES} for side in ("erp", "odoo")}

    samples = {"firstUse": empty(), "warm": empty()}
    servers = {}
    checksums = {}
    field_counts = {}
    partner_counts = {}
    environment = dict(config["environment"])
    environment["startedUtc"] = datetime.now(timezone.utc).isoformat(timespec="seconds")
    if hasattr(os, "getloadavg"):
        environment["hostLoad1m5m15mAtStart"] = [round(n, 2) for n in os.getloadavg()]
    cold_odoo = config["odoo"]["freshEndpoints"]
    ensure(len(cold_odoo) >= 3 and len(set(cold_odoo)) == len(cold_odoo),
           "At least three independently started reference MCP listeners are required.")
    repeats = config["repeats"]
    ensure(5 <= repeats <= 200, "Choose between 5 and 200 warm samples.")
    with contextlib.ExitStack() as setup:
        otoken = Path(config["odoo"]["tokenFile"]).read_text().strip()
        if fixture:
            etoken = setup.enter_context(fixture_key(fixture))
        else:
            endpoints = config["erp"]["freshEndpoints"]
            ensure(len(endpoints) == len(cold_odoo) and len(set(endpoints)) == len(endpoints),
                   "Cold endpoints must be independently started paired listeners.")
            etoken = Path(config["erp"]["tokenFile"]).read_text().strip()
        for trial, odoo_url in enumerate(cold_odoo):
            with contextlib.ExitStack() as stack:
                erp_url = stack.enter_context(fresh_erp(fixture)) if fixture else endpoints[trial]
                sessions = {"erp": Session(erp_url, etoken), "odoo": Session(odoo_url, otoken)}
                for side, session in sessions.items():
                    stack.callback(session.close)
                    servers[side] = session.initialize()
                measure(sessions, 1, config, samples["firstUse"], trial)
                if trial == len(cold_odoo) - 1:
                    measure(sessions, 3, config, empty())
                    measure(sessions, repeats, config, samples["warm"])
                    for side, session in sessions.items():
                        instance = config["odoo"]["instance"]
                        checksums[side] = verify_fixture(session, side, instance)
                        name, args = tool_request(side, "describe_model", instance)
                        field_counts[side] = len(model_description(side, session.call(name, args))["fields"])
                        name, args = tool_request(side, "count", instance)
                        args["domain"] = []
                        counts = session.call(name, args)
                        partner_counts[side] = counts["data"] if side == "erp" else counts["count"]
                        ensure(partner_counts[side] >= SIZE, "Fixture exceeds visible partner count.")
    results = {phase: {s: {c: stats(xs) for c, xs in cases.items()} for s, cases in sides.items()}
               for phase, sides in samples.items()}
    ensure(checksums["erp"] == checksums["odoo"], "Fixture contents differ between endpoints.")
    environment["finishedUtc"] = datetime.now(timezone.utc).isoformat(timespec="seconds")
    if hasattr(os, "getloadavg"):
        environment["hostLoad1m5m15mAtEnd"] = [round(n, 2) for n in os.getloadavg()]
    return {"servers": servers, "environment": environment, "client": platform.python_version(),
            "fixture": {"model": MODEL, "rows": SIZE, "sha256NameAndCity": checksums["erp"],
                        "metadataFieldCounts": field_counts, "visiblePartnerCounts": partner_counts},
            "results": results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--sdk-fixture", action="store_true", help="provision ERP testkit fixture supplied on stdin")
    args = parser.parse_args()
    config = json.loads(args.manifest.read_text())
    data = run(config, json.load(sys.stdin) if args.sdk_fixture else None)
    Path(config["output"]).write_text(json.dumps(data, indent=2) + "\n")
    print(f"Verified benchmark results written to {config['output']}")


if __name__ == "__main__":
    main()
