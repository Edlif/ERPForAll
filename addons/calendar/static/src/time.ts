/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
export function utc(value: Date): string {
  return value.toISOString().slice(0, 19).replace("T", " ");
}
export function instant(value: string): Date {
  return new Date(value.replace(" ", "T").replace(/Z?$/, "Z"));
}
export function civil(value: Date, zone: string): string {
  const parts = new Intl.DateTimeFormat("en-CA", {
    timeZone: zone,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hourCycle: "h23",
  }).formatToParts(value);
  const part = (key: string) => parts.find((p) => p.type === key)?.value ?? "";
  return (
    part("year") +
    "-" +
    part("month") +
    "-" +
    part("day") +
    "T" +
    part("hour") +
    ":" +
    part("minute") +
    ":" +
    part("second")
  );
}
export function dateAt(day: string, minutes: number, zone: string): Date {
  const desired = Date.parse(day + "T00:00:00Z") + minutes * 60000;
  let guess = desired;
  for (let n = 0; n < 5; n++) {
    const seen = Date.parse(civil(new Date(guess), zone) + "Z");
    if (seen === desired) return new Date(guess);
    guess += desired - seen;
  }
  throw new Error("This local time does not exist in the selected time zone.");
}
export function shiftDay(day: string, days: number): string {
  return new Date(Date.parse(day + "T12:00:00Z") + days * 86400000).toISOString().slice(0, 10);
}
export function monday(day: string): string {
  return shiftDay(day, -((new Date(day + "T12:00:00Z").getUTCDay() + 6) % 7));
}
export interface Person {
  id: number;
  name: string;
  response?: string;
}
export interface Meeting {
  id: number | null;
  name: string;
  owner: string;
  owner_id: number;
  mine: boolean;
  rsvp: string | null;
  start: string;
  end: string;
  zone: string;
  all_day: boolean;
  busy_users: number[];
  revision?: number;
  private?: boolean;
  location?: string;
  description?: string;
  frequency?: string;
  key?: string;
  external_invitation?: boolean;
  destination?: string;
  reminder?: number;
  guests?: string;
  attendees?: Person[];
}
export interface Block {
  name: string;
  start: string;
  end: string;
  user_id: number | null;
  user_name?: string;
  employee_id: number | null;
  kind: string;
  all_day: boolean;
}
export interface Agenda {
  meetings: Meeting[];
  absences: Block[];
  truncated: boolean;
}
export function overlaps(a: Date, b: Date, start: string, end: string): boolean {
  return instant(start) < b && instant(end) > a;
}
export function slots(
  day: string,
  zone: string,
  busy: readonly { start: string; end: string }[],
  minutes: number,
  now: Date,
): Date[] {
  const result: Date[] = [];
  for (let m = 9 * 60; m + minutes <= 17 * 60; m += 30) {
    const begin = dateAt(day, m, zone),
      end = new Date(begin.getTime() + minutes * 60000);
    if (begin >= now && !busy.some((b) => overlaps(begin, end, b.start, b.end))) result.push(begin);
  }
  return result;
}
