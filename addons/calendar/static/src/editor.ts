/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { el, t, type ClientActionEnvironment } from "@erpforall/client";
import { civil, dateAt, instant, utc, type Meeting, type Person } from "./time.js";
export function field(label: string, input: HTMLElement): HTMLLabelElement {
  const element = el("label", undefined, "calendar-field");
  element.append(el("span", label), input);
  return element;
}
function input(type: string, value: string): HTMLInputElement {
  const i = el("input");
  i.type = type;
  i.value = value;
  return i;
}
export function select(options: readonly (readonly [string, string])[], value: string): HTMLSelectElement {
  const s = el("select");
  for (const [key, name] of options) {
    const o = el("option", name);
    o.value = key;
    s.append(o);
  }
  s.value = value;
  return s;
}
export type Call = (method: string, args: Record<string, unknown>, write?: boolean) => Promise<unknown>;
function localValue(v: string, zone: string): Date {
  const [day, time] = v.split("T");
  if (!day || !time) throw new Error(t("Enter a start and end time."));
  const minutes = Number(time.slice(0, 2)) * 60 + Number(time.slice(3, 5));
  return dateAt(day, minutes, zone);
}
export type CalendarForm = HTMLFormElement & { saveDraft: () => Promise<void> };
export function meetingEditor(
  env: Pick<ClientActionEnvironment, "userId" | "run" | "editorLocale">,
  call: Call,
  personChoices: Person[],
  initial: Date,
  row: Meeting | undefined,
  done: () => Promise<void>,
  back: () => void,
  dirty: (d: boolean) => void,
  initialPeople: Person[] = [],
  durationMinutes = 60,
): CalendarForm {
  const form = el("form", undefined, "calendar-editor"),
    zone = row?.zone ?? env.editorLocale.tz;
  const title = input("text", row?.name ?? "");
  title.required = true;
  title.maxLength = 240;
  const first = row ? instant(row.start) : initial,
    last = row ? instant(row.end) : new Date(initial.getTime() + durationMinutes * 60000);
  const start = input("datetime-local", civil(first, zone).slice(0, 16)),
    end = input("datetime-local", civil(last, zone).slice(0, 16));
  start.required = true;
  end.required = true;
  const place = input("text", row?.location ?? ""),
    notes = el("textarea");
  notes.value = row?.description ?? "";
  const secret = input("checkbox", "");
  secret.checked = row?.private ?? false;
  const allDay = input("checkbox", "");
  allDay.checked = row?.all_day ?? false;
  allDay.onchange = () => {
    if (allDay.checked && start.value) {
      const day = start.value.slice(0, 10);
      start.value = day + "T00:00";
      const tomorrow = new Date(Date.parse(day + "T12:00:00Z") + 86400000).toISOString().slice(0, 10);
      end.value = tomorrow + "T00:00";
    }
  };
  const repeat = select(
    [
      ["once", t("Does not repeat")],
      ["daily", t("Daily")],
      ["weekly", t("Weekly")],
      ["monthly", t("Monthly")],
      ["yearly", t("Yearly")],
    ],
    "once",
  );
  const count = input("number", "4");
  count.min = "2";
  count.max = "366";
  const countField = field(t("Occurrences"), count);
  countField.hidden = true;
  repeat.onchange = () => {
    countField.hidden = repeat.value === "once";
  };
  const destination = select(
    [
      ["internal", t("ERP calendar")],
      ["google", "Google Calendar"],
      ["microsoft", "Microsoft 365"],
    ],
    row?.destination ?? "internal",
  );
  destination.disabled = Boolean(row);
  const reminder = select(
    [
      ["0", t("Off")],
      ["5", t("5 minutes")],
      ["15", t("15 minutes")],
      ["30", t("30 minutes")],
      ["60", t("1 hour")],
      ["1440", t("1 day")],
    ],
    String(row?.reminder ?? 15),
  );
  const guests = input("text", row?.guests ?? "");
  function validateDestination() {
    guests.setCustomValidity(
      guests.value.trim() && destination.value === "internal"
        ? t("Choose your connected Google Calendar or Microsoft 365 calendar to invite external guests.")
        : "",
    );
  }
  guests.oninput = validateDestination;
  destination.onchange = validateDestination;
  validateDestination();
  const invited = new Map((row?.attendees ?? initialPeople).map((p) => [p.id, p]));
  const people = el("fieldset"),
    selected = el("div", undefined, "calendar-chips"),
    search = input("search", ""),
    choices = el("select");
  search.setAttribute("aria-label", t("Search colleagues"));
  choices.setAttribute("aria-label", t("Colleague"));
  const display = (list: Person[]) => {
    choices.replaceChildren();
    for (const item of list.filter((v) => v.id !== env.userId && !invited.has(v.id))) {
      const o = el("option", item.name);
      o.value = String(item.id);
      choices.append(o);
    }
  };
  let found = personChoices,
    lookup = 0;
  const draw = () => {
    selected.replaceChildren();
    for (const p of invited.values()) {
      const remove = el("button", p.name + " ×");
      remove.type = "button";
      remove.setAttribute("aria-label", t("Remove") + " " + p.name);
      remove.onclick = () => {
        invited.delete(p.id);
        dirty(true);
        draw();
      };
      selected.append(remove);
    }
    display(found);
  };
  const lookupBtn = el("button", t("Search"));
  lookupBtn.type = "button";
  lookupBtn.onclick = () =>
    env.run(async () => {
      const id = ++lookup;
      const items = (await call("people", { query: search.value })) as Person[];
      if (id === lookup) {
        found = items;
        draw();
      }
    });
  const add = el("button", t("Add attendee"));
  add.type = "button";
  add.onclick = () => {
    const person = found.find((p) => String(p.id) === choices.value);
    if (person) {
      invited.set(person.id, person);
      dirty(true);
      draw();
    }
  };
  people.append(el("legend", t("Attendees")), selected, search, lookupBtn, choices, add);
  draw();
  const save = el("button", row ? t("Save changes") : t("Create meeting"), "erp-button erp-button-primary");
  save.type = "submit";
  const cancel = el("button", t("Back"), "erp-button");
  cancel.type = "button";
  cancel.onclick = back;
  form.append(
    field(t("Subject"), title),
    field(t("Start") + " · " + zone, start),
    field(t("End") + " · " + zone, end),
    field(t("All day"), allDay),
    field(t("Location"), place),
    people,
    field(t("External guest emails, separated by commas"), guests),
    field(t("Calendar"), destination),
  );
  if (!row) form.append(field(t("Repeat"), repeat), countField);
  form.append(
    field(t("Reminder"), reminder),
    field(t("Private meeting"), secret),
    field(t("Notes"), notes),
    save,
    cancel,
  );
  const key = row?.key ?? crypto.randomUUID();
  form.oninput = () => dirty(true);
  async function saveDraft() {
    if (save.disabled) return;
    if (!form.reportValidity()) throw new Error(t("Complete the meeting details."));
    const editable = Array.from(
      form.querySelectorAll<HTMLInputElement | HTMLButtonElement | HTMLSelectElement | HTMLTextAreaElement | HTMLFieldSetElement>(
        "input:enabled, button:enabled, select:enabled, textarea:enabled, fieldset:enabled",
      ),
    );
    for (const control of editable) control.disabled = true;
    form.setAttribute("aria-busy", "true");
    try {
      const payload = {
        key,
        name: title.value,
        location: place.value,
        description: notes.value,
        start: utc(localValue(start.value, zone)),
        end: utc(localValue(end.value, zone)),
        zone,
        all_day: allDay.checked,
        private: secret.checked,
        frequency: row ? "once" : repeat.value,
        count: row || repeat.value === "once" ? 1 : Number(count.value),
        destination: destination.value,
        reminder: Number(reminder.value),
        attendees: [...invited.keys()],
        guests: guests.value
          .split(",")
          .map((v) => v.trim())
          .filter(Boolean),
      };
      await call(
        "save_meeting",
        { event_id: row?.id ?? 0, revision: row?.revision ?? 0, payload: JSON.stringify(payload) },
        true,
      );
      dirty(false);
      await done();
    } finally {
      form.removeAttribute("aria-busy");
      for (const control of editable) control.disabled = false;
    }
  }
  form.onsubmit = (e) => {
    e.preventDefault();
    env.run(saveDraft);
  };
  return Object.assign(form, { saveDraft });
}
