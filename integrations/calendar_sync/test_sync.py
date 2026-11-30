# SPDX-License-Identifier: MIT OR Apache-2.0
import copy
import tempfile
import unittest
from datetime import date
from pathlib import Path
from typing import ClassVar
from unittest.mock import patch

from providers import Provider, Status, SyncError, content, deleted, draft
from worker import state, sync


def local():
    return {
        "id": 1,
        "name": "Design review",
        "key": "native-key",
        "occurrence": 0,
        "revision": 1,
        "cancelled": False,
        "zone": "Asia/Jakarta",
        "start": "2026-12-01 02:00:00",
        "end": "2026-12-01 03:00:00",
        "all_day": False,
        "private": True,
        "description": "",
        "location": "",
        "attendees": [],
        "guests": "",
        "reminder": 15,
    }


class ERP:
    def __init__(self):
        self.rows = {1: local()}
        self.choice = ""
        self.conflicts = []

    def call(self, method, **args):
        if method == "sync_identity":
            return {"user_id": 3, "company_id": 1}
        if method == "sync_conflict":
            self.conflicts.append(args)
            return self.choice
        if method == "conflict_choice":
            return True
        raise AssertionError(method)

    def items(self, _provider):
        return copy.deepcopy(list(self.rows.values()))

    def apply(self, provider, event, existing, key):
        row = copy.deepcopy(existing if existing else local())
        row["id"] = existing["id"] if existing else max(self.rows) + 1
        row["revision"] = existing["revision"] + 1 if existing else 1
        if deleted(event):
            row["cancelled"] = True
        else:
            doc = draft(event, provider, key, existing)
            row.update(doc)
            row["guests"] = ",".join(doc["guests"])
        self.rows[row["id"]] = row
        return row["id"], row["revision"]


class Google:
    name = "google"
    google = True
    zone = "Asia/Jakarta"

    def __init__(self):
        self.events = {}
        self.writes = 0
        self.expire = False

    def identity(self):
        return "training"

    def get(self, remote):
        return self.events.get(remote)

    def pages(self, cursor, anchor):
        if cursor and self.expire:
            self.expire = False
            raise Status(410)
        yield list(self.events.values()), "next"

    def push(self, row, remote, etag, key):
        self.writes += 1
        item = content(row, True)
        item.update(id=remote or key, etag=f"v{self.writes}")
        self.events[item["id"]] = item
        return item


class CalendarTests(unittest.TestCase):
    cfg: ClassVar[dict] = {
        "origin": "http://localhost",
        "database": "test",
        "provider": "google",
    }

    def test_remote_edit_conflict_resolution_and_cursor_reset(self):
        with tempfile.TemporaryDirectory() as tmp:
            db = state(Path(tmp) / "sync.db")
            self.addCleanup(db.close)
            erp, provider = ERP(), Google()
            sync(self.cfg, db, erp, provider)
            self.assertEqual(provider.writes, 1)
            remote = next(iter(provider.events.values()))
            remote.update(summary="Different title", etag="v2")
            erp.rows[1].update(name="Local proposal", revision=2)
            sync(self.cfg, db, erp, provider)
            self.assertEqual(erp.rows[1]["name"], "Local proposal")
            self.assertEqual(provider.writes, 1)
            self.assertIn("Different title", erp.conflicts[-1]["summary"])
            erp.choice = "remote"
            sync(self.cfg, db, erp, provider)
            self.assertEqual(erp.rows[1]["name"], "Different title")
            self.assertEqual(
                db.execute("SELECT count(*) FROM conflict").fetchone()[0], 0
            )
            provider.expire = True
            sync(self.cfg, db, erp, provider)
            self.assertEqual(len(erp.rows), 1)
            remote.update(status="cancelled", etag="v3")
            sync(self.cfg, db, erp, provider)
            self.assertTrue(erp.rows[1]["cancelled"])

    def test_provider_time_roundtrip_and_pagination(self):
        row = local()
        row.update(all_day=True, start="2026-11-30 17:00:00", end="2026-12-01 17:00:00")
        doc = content(row, True)
        self.assertEqual(doc["start"], {"date": "2026-12-01"})
        doc["_calendar_zone"] = "Asia/Jakarta"
        self.assertEqual(draft(doc, "google", "x")["start"], row["start"])
        graph = content(local(), False)
        self.assertEqual(graph["start"]["timeZone"], "Asia/Jakarta")
        provider = Provider("microsoft", "fixture")
        next_link = (
            "https://graph.microsoft.com/v1.0/me/calendarView/delta?$skiptoken=fixture"
        )
        with patch.object(
            provider,
            "api",
            side_effect=[
                {"value": [{"id": "a"}], "@odata.nextLink": next_link},
                {"value": [{"id": "b"}], "@odata.deltaLink": "final"},
            ],
        ) as api:
            pages = list(provider.pages(None, date(2026, 12, 1)))
        self.assertEqual(pages[-1][1], "final")
        self.assertEqual(api.call_args_list[1].args[1], next_link)

    def test_untrusted_pagination_rejected_before_authentication(self):
        with self.assertRaisesRegex(SyncError, "changed provider"):
            Provider("microsoft", "fixture").api(
                "GET", "https://unrelated.invalid/next"
            )


if __name__ == "__main__":
    unittest.main()
