# SPDX-License-Identifier: MIT OR Apache-2.0
"""Per-user, two-way calendar connector. See docs/workforce.md for deployment."""

import argparse
import contextlib
import fcntl
import http.client
import json
import os
import sqlite3
import sys
import time
import tomllib
from datetime import date
from pathlib import Path
from urllib.error import URLError
from urllib.parse import urlsplit
from uuid import UUID

from providers import (
    Provider,
    Status,
    SyncError,
    UnsupportedEvent,
    deleted,
    draft,
    identity_key,
    token_of,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "helpdesk"))
from oauth_mailbox import MailError, TemporaryOAuthError, bearer, connect, secret

SCOPES = {
    "google": "https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/calendar.calendars.readonly",
    "microsoft": "offline_access https://graph.microsoft.com/Calendars.ReadWrite",
}


class ERP:
    def __init__(self, cfg):
        self.cfg = cfg
        uri = urlsplit(cfg["origin"])
        if (
            uri.username
            or uri.password
            or uri.query
            or uri.fragment
            or uri.path not in ("", "/")
            or not (
                uri.scheme == "https"
                or (
                    uri.scheme == "http"
                    and uri.hostname in ("127.0.0.1", "localhost", "::1")
                )
            )
        ):
            raise SyncError(
                "Choose an HTTPS ERP origin or a loopback development server."
            )
        self.uri = uri

    def call(self, method, **args):
        conn = (
            http.client.HTTPSConnection
            if self.uri.scheme == "https"
            else http.client.HTTPConnection
        )(self.uri.hostname, self.uri.port, timeout=35)
        try:
            args["context"] = {"allowed_company_ids": [self.cfg["company_id"]]}
            conn.request(
                "POST",
                "/json/2/calendar.event/" + method,
                json.dumps(args).encode(),
                {
                    "Authorization": "Bearer "
                    + secret(self.cfg["api_key_file"]).decode(),
                    "Content-Type": "application/json",
                    "X-ERP-Database": self.cfg["database"],
                },
            )
            response = conn.getresponse()
            if response.status != 200:
                if response.status in (408, 429, 500, 502, 503, 504):
                    raise Status(response.status, response.getheader("Retry-After"))
                raise SyncError(f"ERP {method} returned HTTP {response.status}.")
            raw = response.read(16 * 1024 * 1024 + 1)
            if len(raw) > 16 * 1024 * 1024:
                raise SyncError("ERP calendar response exceeded its size limit.")
            return json.loads(raw)
        finally:
            conn.close()

    def items(self, provider):
        after = 0
        while True:
            rows = self.call("sync_page", provider=provider, after_id=after)
            yield from rows
            if len(rows) < 200:
                return
            after = rows[-1]["id"]

    def apply(self, provider, event, existing, key):
        if deleted(event):
            if existing and not existing["cancelled"]:
                self.call(
                    "cancel_meeting",
                    event_id=existing["id"],
                    revision=existing["revision"],
                    following=False,
                )
                return existing["id"], existing["revision"] + 1
            return (existing["id"], existing["revision"]) if existing else (0, 0)
        payload = draft(event, provider, key, existing)
        result = self.call(
            "save_meeting",
            event_id=existing["id"] if existing else 0,
            revision=existing["revision"] if existing else 0,
            payload=json.dumps(payload),
        )
        return result["id"], result["revision"]


def state(path):
    path = Path(path)
    if path.is_symlink():
        raise SyncError("Use a private calendar state file.")
    db = sqlite3.connect(path)
    os.chmod(path, 0o600)
    db.row_factory = sqlite3.Row
    db.executescript("""
      CREATE TABLE IF NOT EXISTS link(remote TEXT PRIMARY KEY, local INTEGER NOT NULL UNIQUE, revision INTEGER NOT NULL, etag TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS quarantine(remote TEXT PRIMARY KEY, reason TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS resolved(local INTEGER NOT NULL, fingerprint TEXT NOT NULL, PRIMARY KEY(local,fingerprint));
      CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS conflict(remote TEXT PRIMARY KEY, local INTEGER NOT NULL, revision INTEGER NOT NULL, etag TEXT NOT NULL, choice TEXT);
    """)
    return db


def meta(db, key):
    row = db.execute("SELECT value FROM meta WHERE key=?", (key,)).fetchone()
    return row[0] if row else None


def remember(db, remote, local, revision, etag, resolution=None):
    with db:
        db.execute(
            "INSERT INTO link VALUES(?,?,?,?) ON CONFLICT(remote) DO UPDATE SET local=excluded.local,revision=excluded.revision,etag=excluded.etag",
            (remote, local, revision, etag),
        )
        db.execute("DELETE FROM conflict WHERE remote=?", (remote,))
        if resolution:
            db.execute(
                "INSERT OR IGNORE INTO resolved VALUES(?,?)", (local, resolution)
            )


def sync(cfg, db, erp, provider):
    identity = erp.call("sync_identity")
    binding = identity_key(
        cfg["origin"],
        cfg["database"],
        identity["company_id"],
        identity["user_id"],
        provider.name,
        provider.identity(),
    )
    if meta(db, "binding") not in (binding, None):
        raise SyncError(
            "State belongs to another ERP user, company, or calendar. Select its original connection."
        )
    with db:
        db.execute("INSERT OR IGNORE INTO meta VALUES('binding',?)", (binding,))

    def finish_decisions():
        for resolution in list(db.execute("SELECT local,fingerprint FROM resolved")):
            erp.call(
                "conflict_choice",
                event_id=resolution["local"],
                fingerprint=resolution["fingerprint"],
                choice="complete",
            )
            with db:
                db.execute(
                    "DELETE FROM resolved WHERE local=? AND fingerprint=?",
                    tuple(resolution),
                )

    finish_decisions()
    items = {r["id"]: r for r in erp.items(provider.name)}
    by_key = {r["key"]: r for r in items.values() if not r["occurrence"]}
    outbound = {
        identity_key(binding, r["key"], r["occurrence"]): r for r in items.values()
    }
    transaction_ids = {str(UUID(k[:32])): v for k, v in outbound.items()}
    cursor = meta(db, "cursor")
    today = date.today()
    anchor = date.fromisoformat(meta(db, "anchor") or today.isoformat())
    if (today - anchor).days >= 30:
        cursor, anchor = None, today
    processed = set()

    def merge(remote, event):
        if event:
            event["_calendar_zone"] = getattr(provider, "zone", "UTC")
        link = db.execute("SELECT * FROM link WHERE remote=?", (remote,)).fetchone()
        local = items.get(link["local"]) if link else None
        key = "import-" + identity_key(binding, remote)
        if link and not local:
            raise SyncError("An ERP meeting linked to this calendar is missing.")
        if not link and not deleted(event):
            # Recover either side of an interrupted create before considering a new import.
            recovered = (
                outbound.get(remote)
                if provider.google
                else transaction_ids.get(event.get("transactionId"))
            )
            local = by_key.get(key) or recovered
            if local:
                remember(db, remote, local["id"], local["revision"], token_of(event))
                processed.add(local["id"])
                return
        if not link and deleted(event):
            recovered = by_key.get(key)
            if recovered and recovered.get("external_invitation"):
                lid, rev = erp.apply(provider.name, event, recovered, key)
                remember(db, remote, lid, rev, token_of(event))
                processed.add(lid)
            return
        remote_changed = bool(link and token_of(event) != link["etag"])
        local_changed = bool(link and local["revision"] != link["revision"])
        if (
            local
            and local.get("external_invitation")
            and (remote_changed or local_changed)
        ):
            lid, rev = erp.apply(provider.name, event, local, key)
            remember(db, remote, lid, rev, token_of(event))
            processed.add(lid)
            return
        if local_changed and remote_changed:
            conflict = db.execute(
                "SELECT * FROM conflict WHERE remote=?", (remote,)
            ).fetchone()
            choice = (
                conflict["choice"]
                if conflict
                and conflict["revision"] == local["revision"]
                and conflict["etag"] == token_of(event)
                else None
            )
            fingerprint = identity_key(remote, local["revision"], token_of(event))
            provider_copy = (
                None if deleted(event) else draft(event, provider.name, key, local)
            )
            summary = (
                "Cancelled on connected calendar"
                if provider_copy is None
                else f"{provider_copy['name'][:240]} · {provider_copy['start']} — {provider_copy['end']} UTC"
            )
            decision = erp.call(
                "sync_conflict",
                event_id=local["id"],
                fingerprint=fingerprint,
                summary=summary,
            )
            choice = choice or decision
            if choice == "local":
                if deleted(event) and not local["cancelled"]:
                    # Re-create a deleted remote occurrence under a fresh, retry-stable identity.
                    stable = identity_key(
                        binding,
                        local["key"],
                        local["occurrence"],
                        "restore",
                        local["revision"],
                    )
                    pushed = provider.push(local, None, None, stable)
                    with db:
                        db.execute(
                            "INSERT OR IGNORE INTO resolved VALUES(?,?)",
                            (local["id"], fingerprint),
                        )
                        db.execute("DELETE FROM link WHERE remote=?", (remote,))
                        db.execute("DELETE FROM conflict WHERE remote=?", (remote,))
                        db.execute(
                            "INSERT INTO link VALUES(?,?,?,?)",
                            (
                                pushed["id"],
                                local["id"],
                                local["revision"],
                                token_of(pushed),
                            ),
                        )
                else:
                    pushed = (
                        None
                        if deleted(event)
                        else provider.push(
                            local,
                            remote,
                            token_of(event),
                            identity_key(binding, local["key"], local["occurrence"]),
                        )
                    )
                    remember(
                        db,
                        remote,
                        local["id"],
                        local["revision"],
                        token_of(pushed),
                        fingerprint,
                    )
            elif choice == "remote":
                lid, rev = erp.apply(provider.name, event, local, key)
                remember(db, remote, lid, rev, token_of(event), fingerprint)
            else:
                with db:
                    db.execute(
                        "INSERT OR REPLACE INTO conflict VALUES(?,?,?,?,NULL)",
                        (remote, local["id"], local["revision"], token_of(event)),
                    )
                processed.add(local["id"])
                return
            finish_decisions()
        elif not link or remote_changed:
            lid, rev = erp.apply(provider.name, event, local, key)
            remember(db, remote, lid, rev, token_of(event))
        elif local_changed:
            return  # send from the outbound pass
        if local:
            processed.add(local["id"])
        elif not deleted(event):
            processed.add(lid)

    def reconcile(remote, event):
        try:
            merge(remote, event)
        except UnsupportedEvent as exc:
            with db:
                db.execute(
                    "INSERT OR REPLACE INTO quarantine VALUES(?,?)", (remote, str(exc))
                )
            print(
                f"Review calendar event {identity_key(remote)[:12]}: {exc}",
                file=sys.stderr,
            )
            return
        with db:
            db.execute("DELETE FROM quarantine WHERE remote=?", (remote,))

    def pull(token):
        last = None
        latest = {}
        for events, next_cursor in provider.pages(token, anchor):
            for event in events:
                latest[event["id"]] = event
            if next_cursor:
                last = next_cursor
        for remote, event in latest.items():
            # Delta can contain repeated, sparse and unordered Graph entities.
            # Retrieve the authoritative event once, including for removed occurrences.
            reconcile(remote, event if provider.google else provider.get(remote))
        if not last:
            raise SyncError(
                "Provider did not return a completed synchronization cursor."
            )
        return last

    try:
        cursor_after = pull(cursor)
    except Status as exc:
        if exc.code != 410 or not cursor:
            raise
        cursor = None
        cursor_after = pull(None)
    # Refresh old mappings after a full inventory or a pending conflict; absence from
    # the look-ahead window alone never cancels a meeting.
    lookup = (
        "SELECT remote,local FROM link"
        if not cursor
        else "SELECT remote,local FROM conflict"
    )
    for row in list(db.execute(lookup)):
        if row["local"] not in processed:
            reconcile(row["remote"], provider.get(row["remote"]))
    for local in items.values():
        if local["id"] in processed:
            continue
        link = db.execute("SELECT * FROM link WHERE local=?", (local["id"],)).fetchone()
        if (
            link
            and db.execute(
                "SELECT 1 FROM quarantine WHERE remote=?", (link["remote"],)
            ).fetchone()
        ):
            continue
        if link and local["revision"] == link["revision"]:
            continue
        if local.get("external_invitation"):
            if link:
                reconcile(link["remote"], provider.get(link["remote"]))
            continue
        if not link and (local["cancelled"] or local["key"].startswith("import-")):
            continue
        remote = link["remote"] if link else None
        try:
            result = provider.push(
                local,
                remote,
                link["etag"] if link else None,
                identity_key(binding, local["key"], local["occurrence"]),
            )
        except Status as exc:
            if not link or exc.code not in (404, 410, 412):
                raise
            reconcile(remote, provider.get(remote))
            continue
        remember(
            db, remote or result["id"], local["id"], local["revision"], token_of(result)
        )
    with db:
        db.executemany(
            "INSERT OR REPLACE INTO meta VALUES(?,?)",
            [("cursor", cursor_after), ("anchor", anchor.isoformat())],
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "mode", choices=["connect", "sync", "run", "conflicts", "resolve", "quarantine"]
    )
    parser.add_argument("config", type=Path)
    parser.add_argument("--meeting", type=int)
    parser.add_argument("--prefer", choices=["local", "remote"])
    args = parser.parse_args()
    cfg = tomllib.loads(secret(args.config).decode())
    if cfg["provider"] not in SCOPES:
        raise SyncError("Unknown calendar provider.")
    os.umask(0o077)
    if args.mode == "connect":
        connect(
            cfg, oauth_scope=SCOPES[cfg["provider"]], callback_path="/calendar/callback"
        )
        return
    with open(cfg["state_file"] + ".lock", "a", encoding="utf-8") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SyncError("This calendar connection is already in use.") from None
        with contextlib.closing(state(cfg["state_file"])) as db:
            if args.mode == "quarantine":
                for row in db.execute(
                    "SELECT remote,reason FROM quarantine ORDER BY remote"
                ):
                    print(
                        f"Provider event {identity_key(row['remote'])[:12]}: {row['reason']}"
                    )
                return
            if args.mode == "conflicts":
                for row in db.execute(
                    "SELECT local,revision,choice FROM conflict ORDER BY local"
                ):
                    print(
                        f"Meeting {row[0]}, ERP revision {row[1]}, preferred revision: {row[2] or 'undecided'}"
                    )
                return
            if args.mode == "resolve":
                if not args.meeting or not args.prefer:
                    parser.error("resolve needs --meeting and --prefer")
                with db:
                    if (
                        db.execute(
                            "UPDATE conflict SET choice=? WHERE local=?",
                            (args.prefer, args.meeting),
                        ).rowcount
                        != 1
                    ):
                        raise SyncError("The meeting has no open conflict.")
            retry_seconds = 5
            while True:
                try:
                    provider = Provider(cfg["provider"], bearer(cfg))
                    sync(cfg, db, ERP(cfg), provider)
                except (
                    Status,
                    TemporaryOAuthError,
                    TimeoutError,
                    ConnectionError,
                    URLError,
                ) as exc:
                    if args.mode != "run" or (
                        isinstance(exc, Status)
                        and exc.code not in (408, 429, 500, 502, 503, 504)
                    ):
                        raise
                    delay = max(retry_seconds, getattr(exc, "retry_after", None) or 0)
                    print(
                        f"Calendar service temporarily unavailable. Retrying in {delay} seconds.",
                        file=sys.stderr,
                    )
                    time.sleep(delay)
                    retry_seconds = min(retry_seconds * 2, 300)
                    continue
                if args.mode != "run":
                    break
                retry_seconds = 5
                time.sleep(max(30, int(cfg.get("poll_seconds", 120))))


if __name__ == "__main__":
    try:
        main()
    except (SyncError, MailError) as exc:
        sys.exit(str(exc))
    except (KeyError, ValueError, OSError, sqlite3.Error):
        sys.exit(
            "Calendar sync failed. Check the private connection configuration and retry."
        )
