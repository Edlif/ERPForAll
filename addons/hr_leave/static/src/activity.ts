/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { el, icon, t, type ClientActionEnvironment } from "@erpforall/client";

const states: Record<string, string> = {
  draft: "Draft",
  submitted: "Waiting for manager",
  hr: "Waiting for HR",
  approved: "Approved",
  declined: "Declined",
  cancelled: "Cancelled",
};

export async function loadActivity(
  env: ClientActionEnvironment,
  context: Record<string, unknown>,
  employee: number,
  company: number,
  today: string,
  signal: AbortSignal,
): Promise<HTMLElement> {
  const [requests, holidays] = await Promise.all([
    env.rpc.call(
      "hr.leave.request",
      "search_read",
      {
        context,
        domain: [
          ["company_id", "=", company],
          ["employee_id", "=", employee],
        ],
        fields: ["name", "start_on", "end_on", "state"],
        order: "id desc",
        limit: 4,
      },
      { signal },
    ),
    env.rpc.call(
      "hr.leave.holiday",
      "search_read",
      {
        context,
        domain: [
          ["company_id", "=", company],
          ["location_id", "=", false],
          ["day", ">=", today],
        ],
        fields: ["name", "day"],
        order: "day,id",
        limit: 4,
      },
      { signal },
    ),
  ]);
  const date = new Intl.DateTimeFormat(
    env.editorLocale.lang.replaceAll("_", "-"),
    {
      day: "numeric",
      month: "short",
      year: "numeric",
      timeZone: "UTC",
    },
  );
  const formatDate = (value: unknown) =>
    date.format(new Date(String(value) + "T00:00:00Z"));
  const grid = el("div", undefined, "leave-activity");
  for (const [records, isRequest] of [
    [requests, true],
    [holidays, false],
  ] as const) {
    if (!Array.isArray(records))
      throw new Error(t("Invalid leave activity response."));
    const panel = el("section", undefined, "leave-panel");
    const heading = el(
      "h2",
      isRequest ? t("Recent requests") : t("Upcoming company holidays"),
    );
    heading.prepend(icon(isRequest ? "clipboard-list" : "calendar"));
    panel.append(heading);
    if (records.length === 0)
      panel.append(
        el(
          "p",
          isRequest
            ? t("You have no leave requests yet.")
            : t("No upcoming company-wide holidays."),
          "leave-empty",
        ),
      );
    else {
      const list = el("ul");
      for (const row of records) {
        if (
          !row ||
          typeof row.name !== "string" ||
          (isRequest && !Object.hasOwn(states, row.state))
        )
          throw new Error(t("Invalid leave activity response."));
        const line = el("li"),
          details = el("span");
        const dateLabel =
          isRequest && row.start_on !== row.end_on
            ? formatDate(row.start_on) + " – " + formatDate(row.end_on)
            : formatDate(isRequest ? row.start_on : row.day);
        details.append(el("strong", row.name), el("small", dateLabel));
        line.append(details);
        if (isRequest) {
          const state = el("span", t(states[row.state]!), "leave-state");
          state.dataset.state = row.state;
          line.append(state);
        }
        list.append(line);
      }
      panel.append(list);
    }
    grid.append(panel);
  }
  return grid;
}
