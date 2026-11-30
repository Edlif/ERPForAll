# SPDX-License-Identifier: MIT OR Apache-2.0
"""Two independently paginated calendar services exercised through the real adapters."""

import copy
import tempfile
import unittest
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlsplit

from providers import Provider, Status, SyncError, content, deleted, draft, token_of
from test_sync import ERP, local
from worker import state, sync


class Service:
    def __init__(self, google):
        self.provider = Provider("google" if google else "microsoft", "simulated")
        self.provider.api = self.api
        self.google = google
        self.rows = {}
        self.changes = []
        self.expired = False
        self.inject_race = False

    def change(self, key, **values):
        self.rows[key].update(values)
        self.rows[key]["etag" if self.google else "@odata.etag"] = str(
            len(self.changes) + 1
        )
        self.changes.append(copy.deepcopy(self.rows[key]))

    def add(self, key, data):
        self.rows[key] = dict(data, id=key)
        if self.google:
            self.rows[key].setdefault("organizer", {"self": True})
        else:
            self.rows[key].setdefault("isOrganizer", True)
        self.change(key)
        return copy.deepcopy(self.rows[key])

    def remove(self, key):
        if self.google:
            self.change(key, status="cancelled")
        else:
            del self.rows[key]
            self.changes.append({"id": key, "@removed": {"reason": "deleted"}})

    def api(self, method, url, body=None, headers=None):
        uri = urlsplit(url)
        qs = parse_qs(uri.query)
        path = uri.path
        if path.endswith(("/calendars/primary", "/me/calendar")):
            return {"id": "fixture", "timeZone": "Asia/Jakarta"}
        if "$filter" in qs:
            found = [
                r
                for r in self.rows.values()
                if any(
                    p["value"] in qs["$filter"][0]
                    for p in r.get("singleValueExtendedProperties", [])
                )
            ]
            return {"value": copy.deepcopy(found)}
        if method == "GET" and (path.endswith(("/events", "/calendarView/delta"))):
            cursor = qs.get("syncToken" if self.google else "cursor", [None])[0]
            if cursor and self.expired:
                self.expired = False
                raise Status(410)
            values = (
                list(self.rows.values())
                if cursor is None
                else self.changes[int(cursor) :]
            )
            checkpoint = len(self.changes)
            if self.google:
                return {
                    "items": copy.deepcopy(values),
                    "nextSyncToken": str(checkpoint),
                }
            return {
                "value": copy.deepcopy(values),
                "@odata.deltaLink": self.provider.root.rsplit("/", 1)[0]
                + "/calendarView/delta?cursor="
                + str(checkpoint),
            }
        if method == "POST":
            key = body.get("id") or "graph-" + str(len(self.rows) + 1)
            if key in self.rows:
                raise Status(409)
            return self.add(key, body)
        key = unquote(path.rsplit("/", 1)[1])
        if key not in self.rows:
            raise Status(404)
        if method == "GET":
            return copy.deepcopy(self.rows[key])
        if self.inject_race:
            self.inject_race = False
            self.change(
                key, **{"summary" if self.google else "subject": "Concurrent write"}
            )
        if headers.get("If-Match") != token_of(self.rows[key]):
            raise Status(412)
        if method == "DELETE":
            self.remove(key)
            return {}
        if method != "PATCH":
            raise AssertionError(method)
        self.change(key, **body)
        return copy.deepcopy(self.rows[key]) if self.google else {}


class ProviderWorkflows(unittest.TestCase):
    def test_both_primary_calendars(self):
        for google in (True, False):
            with (
                self.subTest(google=google),
                tempfile.TemporaryDirectory() as workspace,
            ):
                db = state(Path(workspace) / "link.db")
                self.addCleanup(db.close)
                erp, cloud = ERP(), Service(google)
                provider = cloud.provider
                cfg = {
                    "origin": "http://localhost",
                    "database": "uat",
                    "provider": provider.name,
                }

                def run(cfg=cfg, db=db, erp=erp, provider=provider):
                    sync(cfg, db, erp, provider)

                run()
                key = next(iter(cloud.rows))
                title = "summary" if google else "subject"
                self.assertEqual(cloud.rows[key][title], erp.rows[1]["name"])
                erp.rows[1].update(revision=2, name="ERP update")
                run()
                self.assertEqual(cloud.rows[key][title], "ERP update")
                cloud.change(key, **{title: "Cloud update"})
                run()
                self.assertEqual(erp.rows[1]["name"], "Cloud update")
                erp.rows[1].update(revision=4, name="Conflicting ERP update")
                cloud.inject_race = True
                run()
                self.assertTrue(erp.conflicts)
                erp.choice = "local"
                run()
                self.assertEqual(cloud.rows[key][title], "Conflicting ERP update")
                cloud.add("external", content(local(), google))
                cloud.expired = True
                run()
                self.assertEqual(len(erp.rows), 2)
                cloud.remove("external")
                run()
                self.assertTrue(erp.rows[2]["cancelled"])
                erp.rows[1].update(revision=5, cancelled=True)
                run()
                self.assertTrue(deleted(cloud.rows.get(key)))
                run()
                self.assertEqual(len(erp.rows), 2)

    def test_imported_visibility_organizer_and_windows_zone(self):
        event = content(local(), False)
        event.update(
            isAllDay=True,
            sensitivity="normal",
            originalStartTimeZone="SE Asia Standard Time",
            isOrganizer=False,
            start={"dateTime": "2026-12-01T17:00:00", "timeZone": "UTC"},
            end={"dateTime": "2026-12-02T17:00:00", "timeZone": "UTC"},
        )
        item = draft(event, "microsoft", "external")
        self.assertEqual(item["zone"], "Asia/Bangkok")
        self.assertTrue(item["private"] and item["external_invitation"])
        service = Service(False)
        stored = service.add("invited", event)
        with self.assertRaisesRegex(SyncError, "another organizer"):
            service.provider.push(local(), "invited", token_of(stored), "stable")
        google = content(local(), True)
        google.update(
            visibility="default", organizer={"email": "organizer@example.invalid"}
        )
        google_item = draft(google, "google", "external")
        self.assertTrue(google_item["private"] and google_item["external_invitation"])

    def test_received_invitation_is_never_republished_by_owner_of_connection(self):
        for google in (False, True):
            with (
                self.subTest(google=google),
                tempfile.TemporaryDirectory() as workspace,
            ):
                db = state(Path(workspace) / "state")
                self.addCleanup(db.close)
                erp, service = ERP(), Service(google)
                provider = service.provider
                cfg = {
                    "origin": "http://localhost",
                    "database": "uat",
                    "provider": provider.name,
                }
                doc = content(local(), google)
                if google:
                    doc["organizer"] = {"email": "organizer@example.invalid"}
                else:
                    doc["isOrganizer"] = False
                service.add("their-invitation", doc)
                sync(cfg, db, erp, provider)
                received = erp.rows[2]
                self.assertTrue(received["external_invitation"])
                received.update(
                    name="Changed locally", revision=received["revision"] + 1
                )
                service.remove("their-invitation")
                erp.choice = "local"
                sync(cfg, db, erp, provider)
                self.assertTrue(erp.rows[2]["cancelled"])
                self.assertTrue(deleted(service.rows.get("their-invitation")))
                # Simulate a fresh connector ledger after the remote tombstone expired.
                db.execute("DELETE FROM link WHERE local=2")
                erp.rows[2]["cancelled"] = False
                sync(cfg, db, erp, provider)
                self.assertFalse(
                    any(
                        r.get("summary", r.get("subject")) == "Changed locally"
                        for r in service.rows.values()
                    )
                )
                with self.assertRaisesRegex(SyncError, "another organizer"):
                    provider.push(erp.rows[2], None, None, "unused")

    def test_partial_delta_and_quarantined_event_do_not_block_other_changes(self):
        with tempfile.TemporaryDirectory() as workspace:
            db = state(Path(workspace) / "state")
            self.addCleanup(db.close)
            erp, service = ERP(), Service(False)
            provider, cfg = (
                service.provider,
                {"origin": "http://localhost", "database": "uat"},
            )
            sync(cfg, db, erp, provider)
            item = content(local(), False)
            service.add("large", dict(item, subject="a" * 241))
            service.add("ordinary", dict(item, subject="Other meeting"))
            provider.pages = lambda cursor, anchor: iter(
                [
                    ([{"id": "ordinary"}], None),
                    ([{"id": "large"}, {"id": "ordinary"}], "complete"),
                ]
            )
            sync(cfg, db, erp, provider)
            self.assertEqual(len(erp.rows), 2)
            self.assertEqual(erp.rows[2]["name"], "Other meeting")
            self.assertEqual(
                db.execute("SELECT remote FROM quarantine").fetchone()[0], "large"
            )
            service.change("large", subject="Shortened by organizer")
            sync(cfg, db, erp, provider)
            self.assertEqual(len(erp.rows), 3)
            self.assertEqual(
                db.execute("SELECT COUNT(*) FROM quarantine").fetchone()[0], 0
            )

    def test_unrepresentable_guest_and_duration_are_isolated(self):
        item = content(local(), True)
        item["end"]["dateTime"] = "2029-01-01T12:00:00+07:00"
        with self.assertRaisesRegex(SyncError, "duration"):
            draft(item, "google", "test")
        item = content(local(), True)
        item["attendees"] = [{"email": "invalid display name"}]
        with self.assertRaisesRegex(SyncError, "address"):
            draft(item, "google", "test")
