/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import "./time-fields.js";
import { loadActivity } from "./activity.js";
import {
  button,
  el,
  errorMessage,
  icon,
  registerClientAction,
  t,
  type ClientActionEnvironment,
} from "@erpforall/client";

function object(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw new Error(t("Invalid leave balance response."));
  return value as Record<string, unknown>;
}

export async function dashboard(env: ClientActionEnvironment) {
  const company = env.currentCompanyId,
    open = env.openMenuAction,
    draft = env.openDraft;
  if (!company || !open || !draft)
    throw new Error(
      t("Leave requires a current company and navigation services."),
    );
  const abort = new AbortController();
  const context = {
    allowed_company_ids: [company],
    lang: env.editorLocale.lang,
    tz: env.editorLocale.tz,
  };
  const page = el("section", undefined, "leave-dashboard");
  const bar = el("header"),
    heading = el("h1", t("My leave"));
  const request = button(
    t("Request leave"),
    () => env.run(() => draft("hr_leave.my_requests", {})),
    "erp-button erp-button-primary",
  );
  request.prepend(icon("plus"));
  const actions = el("div", undefined, "leave-actions");
  actions.append(request);
  bar.append(heading, actions);
  const stateIcon = el("div", undefined, "view-empty-icon leave-state-icon");
  stateIcon.setAttribute("aria-hidden", "true");
  stateIcon.hidden = true;
  const stateTitle = el("h2", "", "view-empty-title leave-state-title");
  stateTitle.hidden = true;
  const status = el("p", t("Loading balances…"));
  status.setAttribute("role", "status");
  const balances = el("dl", undefined, "leave-balances");
  const records = button(
    t("View my requests"),
    () => env.run(() => open("hr_leave.my_requests")),
    "erp-button",
  );
  const retry = button(t("Retry"), () => env.run(load), "erp-button erp-button-primary view-empty-cta leave-retry");
  retry.prepend(icon("refresh-cw"));
  retry.hidden = true;
  request.disabled = true;
  records.prepend(icon("calendar"));
  actions.append(records);
  const section = el("section", undefined, "leave-panel");
  section.dataset.state = "loading";
  section.append(stateIcon, stateTitle, status, balances, retry);
  const activity = el("div");
  page.append(bar, section, activity);
  env.host.append(page);
  const format = new Intl.NumberFormat(
    env.editorLocale.lang.replaceAll("_", "-"),
    { maximumFractionDigits: 2 },
  );
  async function load() {
    retry.hidden = true;
    try {
      const data = object(
        await env.rpc.call(
          "hr.leave.request",
          "my_balances",
          { context },
          { signal: abort.signal },
        ),
      );
      if (abort.signal.aborted) return;
      balances.replaceChildren();
      activity.replaceChildren();
      if (data.employee_id === null) {
        section.dataset.state = "setup";
        stateIcon.replaceChildren(icon("user-cog"));
        stateIcon.hidden = false;
        stateTitle.textContent = t("Employee profile required");
        stateTitle.hidden = false;
        status.textContent = t(
          "Ask HR to link your account to an active employee in this company.",
        );
        return;
      }
      if (!Array.isArray(data.balances))
        throw new Error(t("Invalid leave balance response."));
      for (const item of data.balances) {
        const row = object(item);
        if (
          typeof row.name !== "string" ||
          (row.minutes !== null &&
            (typeof row.minutes !== "number" ||
              !Number.isSafeInteger(row.minutes)))
        )
          throw new Error(t("Invalid leave balance response."));
        const line = el("div");
        line.dataset.state =
          typeof row.issue === "string"
            ? "attention"
            : row.minutes === null
              ? "unlimited"
              : "allocated";
        line.append(
          el("dt", row.name),
          el(
            "dd",
            typeof row.issue === "string"
              ? row.issue
              : row.minutes === null
                ? t("No allocation required")
                : format.format((row.minutes as number) / 60) +
                  " " +
                  t("hours available"),
          ),
        );
        balances.append(line);
      }
      if (data.balances.length) {
        section.dataset.state = "ready";
        stateIcon.hidden = true;
        stateTitle.hidden = true;
        status.textContent = t("Available balances");
      } else {
        section.dataset.state = "empty";
        stateIcon.replaceChildren(icon("calendar-days"));
        stateIcon.hidden = false;
        stateTitle.textContent = t("No leave balances yet");
        stateTitle.hidden = false;
        status.textContent = t("HR has not configured leave types for this company.");
      }
      request.disabled = data.balances.length === 0;
      if (typeof data.employee_id !== "number" || typeof data.date !== "string")
        throw new Error(t("Invalid leave balance response."));
      const summary = await loadActivity(
        env,
        context,
        data.employee_id,
        company!,
        data.date,
        abort.signal,
      );
      if (!abort.signal.aborted) activity.replaceChildren(summary);
    } catch (error) {
      if (!abort.signal.aborted) {
        section.dataset.state = "error";
        stateIcon.replaceChildren(icon("calendar-days"));
        stateIcon.hidden = false;
        stateTitle.textContent = t("Unable to load leave balances");
        stateTitle.hidden = false;
        status.textContent = errorMessage(error);
        retry.hidden = false;
      }
    }
  }
  await load();
  return {
    dispose() {
      abort.abort();
      page.remove();
    },
  };
}
registerClientAction("hr_leave.my_leave", { create: dashboard });
