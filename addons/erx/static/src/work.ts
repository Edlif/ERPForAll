/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import {
  button, el, errorMessage, fetchApprovalActivity, getModelIconName, icon,
  parseActivityGroupAction, parseActivityMenuData, registerClientAction,
  type ActivityGroupData, type ActivityMenuData, type ClientActionEnvironment, type ClientActionHandle,
} from "@erpforall/client";

const states = ["overdue", "today", "planned"] as const;
const filters = ["groups", "due", "upcoming"] as const;
type State = typeof states[number];

export async function work(env: ClientActionEnvironment): Promise<ClientActionHandle> {
  const { lang, tz } = env.editorLocale;
  const tr = (en: string, id: string) => lang.startsWith("id") ? id : en;
  if (!env.currentCompanyId) throw new Error(tr("Select a company to view your work.", "Pilih perusahaan untuk melihat pekerjaan Anda."));
  const company = env.currentCompanyId;
  const context = { allowed_company_ids: [company], lang, tz };
  const numbers = new Intl.NumberFormat(lang.replaceAll("_", "-"));
  const labels = {
    groups: tr("All groups", "Semua grup"),
    due: tr("Due by today", "Hingga hari ini"),
    upcoming: tr("Upcoming", "Mendatang"),
    overdue: tr("Overdue", "Terlambat"),
    today: tr("Today", "Hari ini"),
    planned: tr("Later", "Berikutnya"),
  };
  let filter = filters.find(key => env.restored === key) ?? "groups";
  const abort = new AbortController();
  const { signal } = abort;
  const root = el("section", undefined, "erx-work");
  const header = el("header");
  const title = el("div");
  const scope = el("p", env.companies.find(c => c.id === company)?.name, "erx-company");
  scope.prepend(icon("workflow"));
  title.append(scope, el("h1", tr("My work", "Pekerjaan saya")));
  const reload = button(tr("Refresh", "Muat ulang"), () => env.run(load), "erp-button");
  reload.prepend(icon("refresh-cw"));
  header.append(title, reload);
  const summary = el("div", undefined, "erx-work-summary");
  const groups = el("section", undefined, "erx-work-groups");
  const status = el("p", undefined, "erx-work-status");
  status.setAttribute("role", "status");
  root.append(header, status, summary, groups);
  env.host.append(root);

  function metric(label: string, link: string, open?: () => Promise<void>) {
    const section = el("section");
    const count = el("strong");
    count.setAttribute("aria-live", "polite");
    section.append(el("h2", label), count);
    if (open) {
      const target = button(link, () => env.run(open), "erx-link");
      target.append(icon("chevron-right"));
      section.append(target);
    }
    summary.append(section);
    return count;
  }

  const due = metric(tr("Overdue or due today", "Terlambat atau jatuh tempo hari ini"),
    tr("My activities", "Aktivitas saya"), env.openActivities);
  const approvals = env.openApprovals && metric(tr("Awaiting my approval", "Menunggu persetujuan saya"),
    tr("Open approvals", "Buka persetujuan"), env.openApprovals);

  function failure(target: HTMLElement, error: unknown) {
    if (signal.aborted) return;
    const alert = el("span", tr("Could not load. ", "Gagal memuat. ") + errorMessage(error), "erx-work-error");
    alert.setAttribute("role", "alert");
    target.replaceChildren(alert);
  }

  async function openGroup(group: ActivityGroupData, state: State) {
    if (signal.aborted || reload.disabled) return;
    reload.disabled = true;
    groups.setAttribute("aria-busy", "true");
    status.textContent = tr("Opening records…", "Membuka data…");
    try {
      const raw = await env.rpc.call("mail.activity", "erp_activity_group_action",
        { context, model: group.model, state }, { signal });
      if (signal.aborted) return;
      const action = parseActivityGroupAction(raw, group.model);
      await env.open(action, { sourceCompanyId: company });
      status.replaceChildren();
    } catch (error) {
      failure(status, error);
    } finally {
      groups.removeAttribute("aria-busy");
      reload.disabled = false;
    }
  }

  function cell(group: ActivityGroupData, state: State) {
    const value = group[`${state}_count`];
    const count = numbers.format(value);
    const item = value
      ? button(count, () => env.run(() => openGroup(group, state)))
      : el("span", count);
    item.dataset["state"] = state;
    item.setAttribute("aria-label", [group.name, labels[state], count].join(", "));
    item.prepend(el("span", labels[state]));
    return item;
  }

  function render(data: ActivityMenuData) {
    // The server badge excludes planned records. Never infer a total from activity IDs.
    due.textContent = numbers.format(data.activity_counter);
    const bar = el("header");
    const heading = el("div");
    heading.append(el("h2", tr("Activities by record type", "Aktivitas menurut jenis data")),
      el("p", tr("Recent open activities only. Each record appears under its earliest deadline.",
        "Hanya aktivitas terbuka terbaru. Setiap dokumen dikelompokkan menurut tenggat terdekat.")));
    const choices = el("div", undefined, "erx-work-choice");
    choices.setAttribute("role", "group");
    choices.setAttribute("aria-label", tr("Filter activity groups", "Saring grup aktivitas"));
    const headings = el("div", undefined, "erx-work-columns");
    headings.setAttribute("aria-hidden", "true");
    headings.append(el("span", tr("Record type", "Jenis data")), ...states.map(state => el("span", labels[state])));
    const rows = el("ul");
    const empty = el("p", undefined, "erx-work-empty");
    empty.setAttribute("role", "status");
    const ordered = [...data.groups].sort((a, b) => b.overdue_count - a.overdue_count || b.today_count - a.today_count);

    function show() {
      rows.replaceChildren();
      for (const group of ordered) {
        if ((filter === "due" && !group.total_count) || (filter === "upcoming" && !group.planned_count)) continue;
        const row = el("li");
        const name = el("strong", group.name);
        name.prepend(icon(getModelIconName(group.model, group.addon)));
        row.append(name, ...states.map(state => cell(group, state)));
        rows.append(row);
      }
      headings.hidden = rows.childElementCount === 0;
      empty.hidden = !headings.hidden;
      if (!empty.hidden) {
        empty.replaceChildren(icon("inbox"), data.groups.length
          ? tr("No groups match this filter.", "Tidak ada grup yang sesuai dengan filter ini.")
          : tr("No open activities in this snapshot.", "Tidak ada aktivitas terbuka dalam ringkasan ini."));
      }
    }
    for (const key of filters) {
      const option = button(labels[key], () => {
        filter = key;
        choices.querySelector('[aria-pressed="true"]')?.setAttribute("aria-pressed", "false");
        option.setAttribute("aria-pressed", "true");
        show();
      });
      option.setAttribute("aria-pressed", String(key === filter));
      choices.append(option);
    }
    bar.append(heading);
    if (data.groups.length) bar.append(choices);
    groups.replaceChildren(bar, headings, rows, empty);
    show();
  }

  async function activities() {
    try {
      const raw = await env.rpc.call("mail.activity", "erp_activity_groups", { context }, { signal });
      if (signal.aborted) return;
      const data = parseActivityMenuData(raw);
      if (data.groups.some(group => !group.name || !group.model || group.total_count !== group.overdue_count + group.today_count)
          || data.activity_counter !== data.groups.reduce((count, group) => count + group.total_count, 0)) {
        throw new Error(tr("Inconsistent activity counts.", "Jumlah aktivitas tidak konsisten."));
      }
      render(data);
    } catch (error) {
      failure(due, error);
    }
  }

  async function reviews() {
    if (!approvals) return;
    try {
      const { total } = await fetchApprovalActivity(env.rpc, context);
      if (!signal.aborted) approvals.textContent = numbers.format(total);
    } catch (error) {
      failure(approvals, error);
    }
  }

  async function load() {
    if (signal.aborted || reload.disabled) return;
    reload.disabled = true;
    status.textContent = tr("Updating work…", "Memperbarui pekerjaan…");
    due.textContent = "…";
    if (approvals) approvals.textContent = "…";
    groups.replaceChildren();
    await Promise.all([activities(), reviews()]);
    status.replaceChildren();
    reload.disabled = false;
  }

  await load();
  return {
    captureState: () => filter,
    dispose() { abort.abort(); root.remove(); },
  };
}

registerClientAction("erx.work", { create: work });
