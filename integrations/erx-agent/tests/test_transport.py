# SPDX-License-Identifier: MIT OR Apache-2.0
"""The agent delegates exactly one typed, read-only ERP operation."""
import json
import secrets
import unittest
from unittest.mock import patch

import httpx
from httpx import AsyncClient

from erfora_agent import transport


class ErpTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.key = secrets.token_urlsafe(32)
        self.reader = transport.Erp("https://erpforall.example.id/", self.key, 7)
        self.data = {"asOf": "2026-03-05", "groups": [
            {"key": "stock_ready", "name": "Transfers ready", "domain": "Inventory",
             "priority": "ready", "count": 7, "hint": "Check the stock transfers."},
        ]}
        self.source = {"model": "erx.work", "method": "agent_brief", "authenticated_company_id": 7}
        self.result = {"structuredContent": {"data": self.data, "source": self.source},
                       "content": [{"type": "text", "text": "untrusted"}], "isError": False}
        self.redirect = False
        self.calls = []
        self.enterContext(patch.object(httpx, "AsyncClient", self.client))

    def client(self, **kwargs):
        self.assertFalse(kwargs["trust_env"])
        self.assertFalse(kwargs["follow_redirects"])
        return AsyncClient(transport=httpx.MockTransport(self.handle), **kwargs)

    def handle(self, request):
        self.assertEqual(str(request.url), "https://erpforall.example.id/erp/mcp")
        self.assertTrue(request.headers["Authorization"] == "Bearer " + self.key)
        self.assertEqual(request.headers["MCP-Protocol-Version"], transport.MCP_VERSION)
        body = json.loads(request.content)
        method = body["method"]
        self.calls.append(method)
        if self.redirect:
            return httpx.Response(307, headers={"location": "https://other.example.id"})
        if method == "initialize":
            result = {"protocolVersion": transport.MCP_VERSION, "capabilities": {"tools": {}}}
        elif method == "notifications/initialized":
            self.assertNotIn("id", body)
            return httpx.Response(202)
        else:
            self.assertEqual(method, "tools/call")
            self.assertEqual(body["params"], {"name": "erx.work.agent_brief", "arguments": {}})
            result = self.result
        return httpx.Response(200, json={"jsonrpc": "2.0", "id": body["id"], "result": result})

    async def test_read_pinned_company_ignores_free_text(self):
        self.assertEqual(await self.reader(), self.data)
        self.assertEqual(self.calls, ["initialize", "notifications/initialized", "tools/call"])

    async def test_deny_other_company_tool_errors_and_unexpected_fields(self):
        for key, value in [("authenticated_company_id", 8), ("method", "write"), ("model", "sale.order")]:
            with patch.dict(self.source, {key: value}), self.assertRaises(transport.Unavailable):
                await self.reader()
        with patch.dict(self.result, isError=True), self.assertRaises(transport.Unavailable):
            await self.reader()
        for changes in [{"count": True}, {"count": -1}, {"ids": []}, {"hint": self.key}]:
            with patch.dict(self.data["groups"][0], changes), self.assertRaises(transport.Unavailable):
                await self.reader()
        self.redirect = True
        with self.assertRaises(transport.Unavailable):
            await self.reader()

    def test_only_fixed_secure_origins(self):
        for url in ("https://host.example/path", "http://example.id", "http://127.0.0.1@other.example.id",
                    "https://host.example/#fragment", "https://host.example/?query", "https://host.example:0"):
            with self.assertRaises(ValueError):
                transport.endpoint(url)
