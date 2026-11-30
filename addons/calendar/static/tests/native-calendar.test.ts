/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, expect, it, vi } from "vitest";
import { meetingCalendar } from "../src/client.js";
import type { Agenda, Meeting } from "../src/time.js";
import type { CalendarProjectionEnvironment } from "@erpforall/client";

const guest: Meeting = {
  id: 17,
  name: "Board meeting",
  owner: "Indah",
  owner_id: 2,
  mine: false,
  rsvp: "pending",
  start: "2027-01-04 01:00:00",
  end: "2027-01-04 02:00:00",
  zone: "Asia/Jakarta",
  all_day: false,
  busy_users: [],
};
function setup() {
  const data: Agenda = {
    meetings: [guest, { ...guest, id: null, name: "Busy", rsvp: null }],
    absences: [
      {
        name: "Public holiday",
        start: "2027-01-04T17:00:00Z",
        end: "2027-01-05T17:00:00Z",
        kind: "holiday",
        user_id: null,
        employee_id: null,
        all_day: true,
      },
    ],
    truncated: false,
  };
  const rpc = vi.fn(async (_model: string, method: string): Promise<unknown> =>
    method === "agenda"
      ? data
      : method === "people" || method === "sync_issues"
        ? []
        : true,
  );
  const reload = vi.fn(async () => {});
  const dialogs = {
    open: vi.fn(({ body, onClose }: { body: HTMLElement; onClose?: () => void }) => {
      document.body.append(body);
      function close() {
        body.remove();
        onClose?.();
      }
      return { dispose: close, close };
    }),
  };
  const env = {
    rpc: { call: rpc },
    context: { allowed_company_ids: [5] },
    editorLocale: { tz: "Asia/Jakarta", lang: "en_US" },
    userId: 4,
    messages: { dialogs },
    run: (f: () => Promise<void>) => void f(),
    date: () => "2027-01-04",
    reload,
  } as unknown as CalendarProjectionEnvironment;
  return { ui: meetingCalendar(env), rpc, dialogs, reload };
}
const period = {
  start: "2027-01-03 17:00:00",
  end: "2027-01-10 17:00:00",
  domain: [],
  limit: 200,
};
afterEach(() => document.body.replaceChildren());
it("binds the ERP calendar range, filters its masked rows, and preserves exclusive holiday stops", async () => {
  const { ui, rpc, reload } = setup();
  const scope = ui.controls.querySelector("select")!;
  scope.value = "team";
  scope.dispatchEvent(new Event("change"));
  expect(reload).toHaveBeenCalledOnce();
  const { records } = await ui.read(period);
  expect(rpc).toHaveBeenCalledWith(
    "calendar.event",
    "agenda",
    {
      start: period.start,
      end: period.end,
      team: true,
      context: { allowed_company_ids: [5] },
    },
    expect.anything(),
  );
  expect(records).toHaveLength(3);
  expect(ui.canOpen(records[0]!)).toBe(true);
  expect(ui.canOpen(records[1]!)).toBe(false);
  expect(ui.canOpen(records[2]!)).toBe(false);
  expect(records[2]!["end_at"]).toBe("2027-01-05 16:59:59");
  const filtered = await ui.read({
    ...period,
    domain: [["name", "ilike", "Board"]],
  });
  expect(filtered.records).toHaveLength(1);
  const byOwner = await ui.read({ ...period, domain: [["owner_id", "ilike", "inda"]] });
  expect(byOwner.records.map(row => row["name"])).toEqual(["Board meeting", "Busy"]);
  expect((await ui.read({ ...period, domain: [["owner_id", "=", 2]] })).records).toEqual(byOwner.records);
  ui.dispose();
});
it("opens the meeting dialog from New event and lets an invitee RSVP through their detail", async () => {
  const { ui, rpc, dialogs, reload } = setup();
  await ui.create!(new Date("2027-01-05T03:00:00Z"));
  expect(dialogs.open).toHaveBeenCalledWith(
    expect.objectContaining({ title: "New meeting" }),
  );
  expect(
    document.querySelector("input[type=datetime-local]")?.getAttribute("type"),
  ).toBe("datetime-local");
  const { records } = await ui.read(period);
  await ui.open(records[0]!);
  const accept = [...document.querySelectorAll("button")].find(
    (b) => b.textContent === "Accept",
  )!;
  expect(accept).toBeTruthy();
  accept.click();
  await vi.waitFor(() => expect(reload).toHaveBeenCalled());
  expect(rpc).toHaveBeenCalledWith(
    "calendar.event",
    "respond",
    expect.objectContaining({ event_id: 17, response: "accepted" }),
    expect.objectContaining({ write: true }),
  );
  ui.dispose();
});

it("only the latest dialog opens and the shell observes dirty and pending meeting edits", async () => {
  const { ui, rpc, dialogs } = setup();
  let resolveFree!: (value: unknown) => void;
  rpc.mockImplementationOnce(() => new Promise(resolve => { resolveFree = resolve; }));
  const free = [...ui.controls.querySelectorAll("button")].find(b => b.textContent === "Find free time")!;
  free.click();
  const date = new Date("2027-01-05T03:00:00Z");
  await ui.create!(date);
  function modify() {
    const subject = document.querySelector<HTMLInputElement>("form input")!;
    subject.value = "Quarterly planning";
    subject.dispatchEvent(new Event("input", { bubbles: true }));
  }
  modify();
  expect(ui.edits!.dirty()).toBe(true);
  resolveFree([]);
  await vi.waitFor(() => expect(free.disabled).toBe(false));
  expect(dialogs.open).toHaveBeenCalledTimes(1);
  expect(ui.edits!.dirty()).toBe(true);
  let resolveSave!: (value: unknown) => void;
  rpc.mockImplementationOnce(() => new Promise(resolve => { resolveSave = resolve; }));
  const save = ui.edits!.save();
  expect(ui.edits!.busy()).toBe(true);
  ui.edits!.discard();
  expect(ui.edits!.dirty()).toBe(true);
  resolveSave(true);
  await save;
  expect(ui.edits!.busy()).toBe(false);
  expect(ui.edits!.dirty()).toBe(false);
  await ui.create!(date);
  modify();
  ui.edits!.discard();
  expect(document.querySelector("form")).toBeNull();
  expect(ui.edits!.dirty()).toBe(false);
  await ui.create!(date);
  modify();
  ui.dispose();
  expect(ui.edits!.dirty()).toBe(false);
  expect(document.querySelector("form")).toBeNull();
});

it("locks meeting inputs until the save finishes and restores editable controls after failure", async () => {
  const { ui, rpc } = setup();
  await ui.open({ meeting: { ...guest, mine: true, rsvp: null } });
  [...document.querySelectorAll("button")].find(b => b.textContent === "Edit this meeting")!.click();
  await vi.waitFor(() => expect(document.querySelector("form")).toBeTruthy());
  const form = document.querySelector("form")!;
  const subject = form.querySelector("input")!;
  const destination = [...form.querySelectorAll("select")].find(select => select.value === "internal")!;
  expect(destination.disabled).toBe(true);
  subject.value = "Updated subject";
  subject.dispatchEvent(new Event("input", { bubbles: true }));
  let rejectSave!: (reason: Error) => void;
  rpc.mockImplementationOnce(() => new Promise((_resolve, reject) => { rejectSave = reject; }));
  const saving = ui.edits!.save();
  expect(form.getAttribute("aria-busy")).toBe("true");
  expect(form.querySelectorAll("input:enabled, button:enabled, select:enabled, textarea:enabled")).toHaveLength(0);
  rejectSave(new Error("Connection interrupted"));
  await expect(saving).rejects.toThrow("Connection interrupted");
  expect(ui.edits!.dirty()).toBe(true);
  expect(ui.edits!.busy()).toBe(false);
  expect(subject.disabled).toBe(false);
  expect(subject.value).toBe("Updated subject");
  expect(form.hasAttribute("aria-busy")).toBe(false);
  expect(destination.disabled).toBe(true);
  await ui.edits!.save();
  expect(ui.edits!.dirty()).toBe(false);
  expect(document.querySelector("form")).toBeNull();
  ui.dispose();
});
