# SPDX-License-Identifier: MIT OR Apache-2.0
"""Adapters for the signed-in user's primary Google and Microsoft calendars."""

import json
from datetime import UTC, datetime, time, timedelta
from hashlib import sha256
from html.parser import HTMLParser
from http.client import HTTPSConnection
from urllib.parse import quote, urlencode, urlsplit
from uuid import UUID
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from babel.core import get_global

GOOGLE = "https://www.googleapis.com/calendar/v3/calendars/primary/events"
GRAPH = "https://graph.microsoft.com/v1.0/me"
GRAPH_PROPERTY = (
    "String {0350c24a-26e2-47b4-9852-29816d8c2e29} Name ERPForAllCalendarKey"
)


class SyncError(Exception):
    """An operator-facing error without request bodies or credentials."""


class UnsupportedEvent(SyncError):
    """One provider event cannot be represented faithfully in ERP."""


class Status(SyncError):
    def __init__(self, code, retry_after=None):
        super().__init__(f"Calendar service returned HTTP {code}.")
        self.code = code
        self.retry_after = (
            int(retry_after) if retry_after and str(retry_after).isdigit() else None
        )


def request(method, url, token, body=None, headers=None):
    parts = urlsplit(url)
    if (
        parts.scheme != "https"
        or parts.hostname not in {"www.googleapis.com", "graph.microsoft.com"}
        or parts.username
        or parts.password
        or parts.port not in (None, 443)
        or parts.fragment
    ):
        raise SyncError("Unrecognized calendar service URL.")
    conn = HTTPSConnection(parts.hostname, timeout=35)
    try:
        path = parts.path + ("?" + parts.query if parts.query else "")
        auth = {
            "Authorization": "Bearer " + token,
            "Content-Type": "application/json",
            **(headers or {}),
        }
        conn.request(
            method, path, json.dumps(body).encode() if body is not None else None, auth
        )
        response = conn.getresponse()
        if response.status >= 300:
            raise Status(response.status, response.getheader("Retry-After"))
        data = response.read(16 * 1024 * 1024 + 1)
        if len(data) > 16 * 1024 * 1024:
            raise SyncError("Calendar response too large.")
        return json.loads(data) if data else {}
    finally:
        conn.close()


def erp_time(value):
    return value.astimezone(UTC).strftime("%Y-%m-%d %H:%M:%S")


def local_stamp(value, zone):
    return datetime.fromisoformat(value).replace(tzinfo=UTC).astimezone(ZoneInfo(zone))


class Plain(HTMLParser):
    def __init__(self):
        super().__init__()
        self.words = []

    def handle_data(self, data):
        self.words.append(data)


def canonical_zone(name):
    try:
        return ZoneInfo(name).key
    except (ZoneInfoNotFoundError, ValueError):
        mapped = get_global("windows_zone_mapping").get(name)
        if not mapped:
            raise SyncError(
                "Unrecognized event time zone. Check the connected calendar."
            ) from None
        return mapped


def other_organizer(event, google):
    if google:
        organizer = event.get("organizer", {})
        return organizer.get("self") is not True
    return event.get("isOrganizer") is not True


def draft(event, account, key, local=None):
    try:
        value = _draft(event, account, key, local)
    except (
        ValueError,
        KeyError,
        AttributeError,
        TypeError,
        OverflowError,
        SyncError,
    ) as exc:
        raise UnsupportedEvent(
            "The provider event has unsupported dates, fields or time zone."
        ) from exc
    limits = {"name": 240, "description": 8192, "location": 500}
    for field, limit in limits.items():
        if (
            not isinstance(value[field], str)
            or len(value[field].encode()) > limit
            or "\x00" in value[field]
        ):
            raise UnsupportedEvent(
                f"The provider event exceeds the supported {field} limit."
            )
    if len(value["attendees"]) > 100 or len(value["guests"]) > 100:
        raise UnsupportedEvent("The provider event exceeds the attendee limit.")
    if not value["name"].strip():
        raise UnsupportedEvent("The provider event needs a nonempty subject.")
    for email in value["guests"]:
        parts = email.split("@")
        if (
            len(email.encode()) > 254
            or len(parts) != 2
            or not all(parts)
            or any(c.isspace() or not c.isprintable() or c in ",;<>" for c in email)
        ):
            raise UnsupportedEvent(
                "The provider event contains an unsupported attendee address."
            )
    start, end = (datetime.fromisoformat(value[k]) for k in ("start", "end"))
    if not (
        1900 <= start.year <= 2200
        and 1900 <= end.year <= 2200
        and timedelta(0) < end - start <= timedelta(days=366)
    ):
        raise UnsupportedEvent(
            "The provider event extends outside the supported date range or duration."
        )
    if len(json.dumps(value).encode()) > 32768:
        raise UnsupportedEvent("The provider event exceeds the supported payload size.")
    if type(value["reminder"]) is not int or not 0 <= value["reminder"] <= 10080:
        raise UnsupportedEvent("The provider reminder exceeds seven days.")
    return value


def _draft(event, account, key, local=None):
    """Normalize a provider occurrence, including exceptions and civil all-day boundaries."""
    google = account == "google"
    start, end = event["start"], event["end"]
    zone = canonical_zone(
        (start.get("timeZone") if google else event.get("originalStartTimeZone"))
        or event.get("_calendar_zone")
        or start.get("timeZone")
        or "UTC"
    )
    all_day = "date" in start if google else bool(event.get("isAllDay"))

    def parse(endpoint):
        raw = endpoint.get("dateTime") or endpoint.get("date")
        dt = datetime.fromisoformat(raw)
        if not dt.tzinfo:
            local_zone = canonical_zone(endpoint.get("timeZone") or zone)
            dt = dt.replace(tzinfo=ZoneInfo(local_zone))
        return erp_time(dt)

    begin, finish = parse(start), parse(end)
    if all_day and any(
        local_stamp(stamp, zone).time() != time.min for stamp in (begin, finish)
    ):
        raise SyncError(
            "The provider supplied an all-day event outside local midnight."
        )
    desc = (
        event.get("description", "")
        if google
        else event.get("body", {}).get("content", "")
    )
    if not google and event.get("body", {}).get("contentType", "").lower() == "html":
        parser = Plain()
        parser.feed(desc)
        desc = " ".join(parser.words)
    addrs = sorted(
        {
            (a.get("email") if google else a.get("emailAddress", {}).get("address", ""))
            or ""
            for a in event.get("attendees", [])
        }
        - {""}
    )
    known = {
        a["email"].casefold(): a["id"]
        for a in (local or {}).get("attendees", [])
        if a.get("email")
    }
    reminder = 0
    if google:
        values = [
            r["minutes"]
            for r in event.get("reminders", {}).get("overrides", [])
            if r.get("method") == "popup"
        ]
        if values:
            reminder = min(values)
    elif event.get("isReminderOn"):
        reminder = event.get("reminderMinutesBeforeStart", 0)
    return {
        "name": (event.get("summary" if google else "subject") or "Busy"),
        "start": begin,
        "end": finish,
        "zone": zone,
        "key": key,
        "all_day": all_day,
        "location": (
            event.get("location")
            if google
            else event.get("location", {}).get("displayName")
        )
        or "",
        "description": desc or "",
        "private": private_event(event, google, local),
        "external_invitation": other_organizer(event, google),
        "restore": bool(local and local["cancelled"]),
        "reminder": reminder,
        "count": 1,
        "frequency": "once",
        "destination": account,
        "guests": [addr for addr in addrs if addr.casefold() not in known],
        "attendees": [
            known[addr.casefold()] for addr in addrs if addr.casefold() in known
        ],
    }


def private_event(event, google, local):
    if google and event.get("visibility") == "public":
        return False
    if (google and event.get("visibility") in ("private", "confidential")) or (
        not google
        and event.get("sensitivity") in ("private", "personal", "confidential")
    ):
        return True
    return local["private"] if local else True


def content(row, google):
    zone = row["zone"]
    start, end = (local_stamp(row[k], zone) for k in ("start", "end"))
    addresses = sorted(
        {a["email"] for a in row["attendees"] if a.get("email")}
        | {a for a in row["guests"].split(",") if a}
    )
    if google:

        def endpoint(dt):
            return (
                {"date": dt.date().isoformat()}
                if row["all_day"]
                else {"dateTime": dt.isoformat(), "timeZone": zone}
            )

        return {
            "summary": row["name"],
            "description": row["description"],
            "location": row["location"],
            "visibility": "private" if row["private"] else "default",
            "start": endpoint(start),
            "end": endpoint(end),
            "attendees": [{"email": a} for a in addresses],
            "reminders": {
                "useDefault": False,
                "overrides": [{"method": "popup", "minutes": row["reminder"]}]
                if row["reminder"]
                else [],
            },
        }

    def endpoint(dt):
        return {
            "dateTime": dt.replace(tzinfo=None).isoformat(timespec="seconds"),
            "timeZone": zone,
        }

    return {
        "subject": row["name"],
        "body": {"contentType": "text", "content": row["description"]},
        "location": {"displayName": row["location"]},
        "sensitivity": "private" if row["private"] else "normal",
        "isAllDay": row["all_day"],
        "start": endpoint(start),
        "end": endpoint(end),
        "attendees": [
            {"emailAddress": {"address": a}, "type": "required"} for a in addresses
        ],
        "isReminderOn": bool(row["reminder"]),
        "reminderMinutesBeforeStart": row["reminder"],
    }


class Provider:
    def __init__(self, name, token):
        self.google = name == "google"
        self.name, self.token = name, token
        self.root = GOOGLE if self.google else GRAPH + "/events"
        self.headers = (
            {}
            if self.google
            else {"Prefer": 'outlook.timezone="UTC", IdType="ImmutableId"'}
        )

    def api(self, method, url, body=None, headers=None):
        if urlsplit(url).hostname != urlsplit(self.root).hostname:
            raise SyncError("Calendar pagination changed provider.")
        return request(
            method, url, self.token, body, {**self.headers, **(headers or {})}
        )

    def identity(self):
        metadata = self.api(
            "GET", GOOGLE.rsplit("/", 1)[0] if self.google else GRAPH + "/calendar"
        )
        self.zone = metadata.get("timeZone", "UTC")
        return metadata["id"]

    def pages(self, cursor, anchor):
        lower = (anchor - timedelta(days=90)).isoformat() + "T00:00:00Z"
        upper = (anchor + timedelta(days=366)).isoformat() + "T00:00:00Z"
        if self.google:
            args = {"singleEvents": "true", "showDeleted": "true", "maxResults": 250}
            args.update(
                {"syncToken": cursor}
                if cursor
                else {"timeMin": lower, "timeMax": upper}
            )
            url = GOOGLE + "?" + urlencode(args)
        else:
            url = cursor or GRAPH + "/calendarView/delta?" + urlencode(
                {"startDateTime": lower, "endDateTime": upper}
            )
        while url:
            page = self.api("GET", url)
            if self.google:
                token = page.get("nextPageToken")
                url = (
                    GOOGLE + "?" + urlencode({**args, "pageToken": token})
                    if token
                    else None
                )
                yield page.get("items", []), page.get("nextSyncToken")
            else:
                url = page.get("@odata.nextLink")
                yield page.get("value", []), page.get("@odata.deltaLink")

    def get(self, remote_id):
        try:
            return self.api("GET", self.root + "/" + quote(remote_id, safe=""))
        except Status as exc:
            if exc.code in (404, 410):
                return None
            raise

    def push(self, row, remote_id, etag, stable):
        if row.get("external_invitation"):
            raise SyncError(
                "An invitation from another organizer cannot be published by this connection."
            )
        doc = content(row, self.google)
        if remote_id:
            if not etag:
                raise SyncError("A calendar update requires a known remote revision.")
            previous = self.get(remote_id)
            if previous is None:
                raise Status(404)
            if other_organizer(previous, self.google):
                raise SyncError(
                    "An invitation from another organizer must be changed on the connected calendar."
                )

            def addresses(data):
                return {
                    str(
                        a.get("email") or a.get("emailAddress", {}).get("address", "")
                    ).casefold()
                    for a in data.get("attendees", [])
                }

            if addresses(previous) == addresses(doc):
                doc.pop("attendees")
            verb = "DELETE" if row["cancelled"] else "PATCH"
            url = (
                self.root
                + "/"
                + quote(remote_id, safe="")
                + ("?sendUpdates=all" if self.google else "")
            )
            result = self.api(
                verb, url, None if row["cancelled"] else doc, {"If-Match": etag}
            )
            if not result and verb != "DELETE":
                result = self.get(remote_id)
            return result
        if row["cancelled"]:
            return None
        if self.google:
            doc["id"] = stable
            try:
                return self.api("POST", GOOGLE + "?sendUpdates=all", doc)
            except Status as exc:
                if exc.code == 409:
                    previous = self.get(stable)
                    if previous and previous.get("status") != "cancelled":
                        return previous
                raise
        # Graph transactionId handles immediate retries; the private extended property also
        # lets us recover a successful create after a crash and a later process restart.
        query = {
            "$filter": f"singleValueExtendedProperties/Any(p: p/id eq '{GRAPH_PROPERTY}' and p/value eq '{stable}')"
        }
        found = self.api("GET", self.root + "?" + urlencode(query)).get("value", [])
        if found:
            return found[0]
        doc.update(
            transactionId=str(UUID(stable[:32])),
            singleValueExtendedProperties=[{"id": GRAPH_PROPERTY, "value": stable}],
        )
        return self.api("POST", self.root, doc)


def token_of(event):
    return (
        ""
        if event is None
        else event.get("etag") or event.get("@odata.etag") or event.get("changeKey", "")
    )


def deleted(event):
    return (
        event is None
        or "@removed" in event
        or event.get("status") == "cancelled"
        or event.get("isCancelled") is True
    )


def identity_key(*parts):
    return sha256(json.dumps(parts, separators=(",", ":")).encode()).hexdigest()
