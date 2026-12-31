/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// Installed workforce apps. Run against a disposable loopback database with the compiled web client.
import assert from "node:assert/strict";
import { randomBytes, randomUUID } from "node:crypto";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { chromium } from "playwright";
import "./browser-utc.mjs";

let input = "";
for await (const chunk of process.stdin) input += chunk;
const { origin, login, password, disposable, evidence } = JSON.parse(input);
assert.equal(disposable, true);
assert.ok(["127.0.0.1", "localhost", "[::1]"].includes(new URL(origin).hostname));
const browser = await chromium.launch({
  executablePath:
    process.env.CHROME_BIN ??
    (process.platform === "darwin"
      ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
      : "/usr/bin/google-chrome"),
});
const suffix = randomUUID().slice(0, 8);
const secret = randomBytes(32).toString("base64url");
const button = (page, name) => page.getByRole("button", { name, exact: true });

async function signIn(user, pass) {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  page.setDefaultTimeout(15000);
  await page.goto(origin + "/erp/login");
  await page.locator('input[name="login"]').fill(user);
  // Strip locator diagnostics for secret fields.
  try {
    await page.locator('input[name="password"]').fill(pass);
  } catch {
    throw new Error("Could not fill the password field.");
  }
  await button(page, "Sign in").click();
  await page.locator(".user-button").waitFor();
  return page;
}

async function rpc(page, model, method, args) {
  const response = await page.evaluate(
    async ({ model, method, args }) => {
      const r = await fetch("/erp/json/2/" + model + "/" + method, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(args),
      });
      const result = await r.json();
      return r.ok ? { result } : { error: result.message || "HTTP " + r.status };
    },
    { model, method, args },
  );
  if (response.error) throw new Error(model + "." + method + " · " + response.error);
  return response.result;
}

async function recordAction(page, label, model, method) {
  await Promise.all([
    page.waitForResponse((r) => r.url().endsWith("/" + model + "/" + method)).then(async (response) => {
      assert.ok(response.ok(), label + " returned HTTP " + response.status());
      await response.json();
    }),
    button(page, label).click(),
  ]);
}

async function reviewFromInbox(page, action, title, reviewStage, evidenceName) {
  await open(page, action);
  const row = page.getByRole("row").filter({ hasText: title });
  await row.getByText(title, { exact: true }).click();
  await page.getByText(reviewStage, { exact: true }).first().waitFor();
  await button(page, "Open document").waitFor();
  await screenshot(page, evidenceName);
  await recordAction(page, "Approve", "approval.request.view", "action_approve");
}

async function xid(page, module, name) {
  const records = await rpc(page, "ir.model.data", "search_read", {
    domain: [
      ["module", "=", module],
      ["name", "=", name],
    ],
    fields: ["res_id"],
    limit: 1,
  });
  assert.equal(records.length, 1, module + "." + name);
  return records[0].res_id;
}

async function create(page, model, values) {
  const ids = await rpc(page, model, "create", { vals_list: [values] });
  assert.ok(Number.isSafeInteger(ids[0]));
  return ids[0];
}

async function staff(admin, company, schedule, role, groupIds, parent) {
  const name = role + " " + suffix;
  const contact = await create(admin, "res.partner", { name, company_id: company });
  const user = await create(admin, "res.users", {
    name,
    login: name,
    password: secret,
    partner_id: contact,
    company_id: company,
    company_ids: [[6, 0, [company]]],
    group_ids: [[6, 0, groupIds]],
    lang: "en_US",
    tz: "UTC",
  });
  const employee = await create(admin, "hr.employee", {
    name,
    user_id: user,
    company_id: company,
    work_schedule_id: schedule,
    ...(parent ? { parent_id: parent } : {}),
  });
  return { name, user, employee };
}
async function screenshot(page, name, mobile = false) {
  if (!evidence) return;
  await mkdir(evidence, { recursive: true });
  if (mobile) await page.setViewportSize({ width: 390, height: 844 });
  try {
    await page.evaluate(
      () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
    );
    await page.screenshot({ path: join(evidence, name + ".png") });
    assert.ok(
      await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
      name + " exceeds viewport",
    );
  } finally {
    if (mobile) await page.setViewportSize({ width: 1440, height: 900 });
  }
}
const open = (page, action, query = "") => page.goto(origin + "/erp/action-" + action + query);
let stage = "sign-in",
  active;
const failures = [];
async function scenario(name, check) {
  if (process.env.WORKFORCE_SCENARIO && !process.env.WORKFORCE_SCENARIO.split(",").includes(name)) return;
  try {
    await check();
    console.log("PASS " + name);
  } catch (error) {
    const detail = active ? (await active.locator("body").innerText()).slice(-600) : "";
    failures.push(name + " · " + error.message + " " + detail);
    console.error("FAIL " + failures.at(-1));
  }
}
try {
  const admin = await signIn(login, password);
  active = admin;
  stage = "provisioning employees";
  const [company, group, finance, hr, schedule, leave, weeks, expenses, analysis, spend, inbox] = await Promise.all(
    [
      ["base", "main_company"],
      ["base", "group_user"],
      ["account", "group_account_user"],
      ["hr", "group_hr_user"],
      ["hr_leave", "office_schedule"],
      ["hr_leave", "dashboard_action"],
      ["hr_timesheet", "weekly"],
      ["hr_expense", "action_claims"],
      ["hr_expense", "action_actuals"],
      ["hr_expense", "spend_action"],
      ["approvals", "requests_window"],
    ].map(([m, n]) => xid(admin, m, n)),
  );
  const lead = await staff(admin, company, schedule, "Manager", [group]);
  const employee = await staff(admin, company, schedule, "Employee", [group], lead.employee);
  const accounting = await staff(admin, company, schedule, "Finance", [group, finance]);
  const reviewer = await staff(admin, company, schedule, "HR", [group, hr]);
  const worker = await signIn(employee.name, secret);
  const manager = await signIn(lead.name, secret);
  const accountant = await signIn(accounting.name, secret);
  await scenario("Calendar", async () => {
    const calendar = await xid(admin, "calendar", "action_meeting_calendar");
    stage = "calendar editor";
    active = worker;
    await open(worker, calendar);
    await worker.locator(".calendar-view").waitFor();
    await button(worker, "New event").first().click();
    const title = "Delivery review " + suffix;
    await worker.getByLabel("Subject", { exact: true }).fill(title);
    assert.equal(
      await worker.evaluate(() => !window.dispatchEvent(new Event("beforeunload", { cancelable: true }))),
      true,
    );

    await worker.getByLabel("Private meeting", { exact: true }).check();
    await worker.getByLabel("Colleague", { exact: true }).selectOption(String(lead.user));
    await button(worker, "Add attendee").click();
    await button(worker, "Create meeting").click();
    await worker.getByRole("button", { name: new RegExp(title) }).waitFor();
    stage = "meeting invitation and RSVP";
    active = manager;
    await open(manager, calendar);
    await manager.getByRole("button", { name: new RegExp(title) }).click();
    await button(manager, "Open").click();
    // RSVP closes the dialog and reloads the grid. Wait for the old chip to leave
    // the DOM before opening the updated meeting.
    const originalChip = await manager.locator(".calendar-event").filter({ hasText: title }).elementHandle();
    await recordAction(manager, "Accept", "calendar.event", "respond");
    if (originalChip) await manager.waitForFunction((chip) => !chip.isConnected, originalChip);

    await manager.getByRole("button", { name: new RegExp(title) }).click();
    await button(manager, "Open").click();
    await manager.getByText(lead.name + " · accepted", { exact: true }).waitFor();
    await open(manager, calendar);
    await manager.locator(".calendar-event").first().waitFor();
    const scales = manager.getByRole("group", { name: "Scale", exact: true });
    for (const scale of ["Day", "Month", "Week"]) {
      await scales.getByRole("button", { name: scale, exact: true }).click();
      await scales
        .locator('button[aria-pressed="true"]')
        .filter({ hasText: new RegExp("^" + scale + "$") })
        .waitFor();
    }
    await screenshot(manager, "calendar-desktop");
    await screenshot(manager, "calendar-mobile", true);
    stage = "private meeting projection";
    active = accountant;
    await open(accountant, calendar);
    await accountant.getByLabel("Calendar scope").selectOption("team");
    await accountant.locator(".calendar-event").filter({ hasText: "Busy" }).first().waitFor();
    assert.equal(await accountant.getByText(title, { exact: true }).count(), 0);
  });
  await scenario("Leave", async () => {
    stage = "leave balance and request";
    active = worker;
    const category = await create(admin, "hr.leave.type", {
      name: "Field leave " + suffix,
      company_id: company,
      needs_balance: false,
      needs_hr: true,
    });
    await open(worker, leave);
    await worker.getByText("Field leave " + suffix, { exact: true }).waitFor();
    const imbalance = await worker.locator(".leave-balances").evaluate((list) => {
      const bounds = list.getBoundingClientRect();
      const cards = [...list.children].map((card) => card.getBoundingClientRect());
      const last = cards.at(-1);
      const firstInRow = cards.find((card) => Math.abs(card.top - last.top) < 1);
      return Math.abs(firstInRow.left - bounds.left - (bounds.right - last.right));
    });
    assert.ok(imbalance < 2, "The last row of leave balances must be centered");
    await screenshot(worker, "leave-desktop");
    await screenshot(worker, "leave-mobile", true);
    await button(worker, "Request leave").click();
    const future = new Date();
    future.setUTCDate(future.getUTCDate() + 14 + ((8 - future.getUTCDay()) % 7));
    const on = future.toISOString().slice(0, 10);
    const request = await create(worker, "hr.leave.request", {
      name: "Field leave",
      employee_id: employee.employee,
      type_id: category,
      reason: "Family appointment",
      start_on: on,
      end_on: on,
    });
    const action = await xid(admin, "hr_leave", "my_requests");
    await open(worker, action, "?id=" + request + "&view_type=form");
    await recordAction(worker, "Submit request", "hr.leave.request", "action_submit");
    const approval = await xid(admin, "hr_leave", "approval_queue");
    const title = "Leave request #" + request;
    await reviewFromInbox(manager, approval, title, "Line manager", "approval-leave-manager");
    const pending = await rpc(worker, "hr.leave.request", "read", { ids: [request], fields: ["state"] });
    assert.equal(pending[0].state, "hr");
    const hrOfficer = await signIn(reviewer.name, secret);
    try {
      active = hrOfficer;
      await reviewFromInbox(hrOfficer, inbox, title, "Additional HR approval", "approval-leave-hr");
    } finally {
      await hrOfficer.close();
      active = worker;
    }
    const verify = await rpc(manager, "hr.leave.request", "read", {
      ids: [request],
      fields: ["state", "minutes"],
    });
    assert.equal(verify[0].state, "approved");
    assert.equal(verify[0].minutes, 480);
  });
  await scenario("Timesheets", async () => {
    stage = "recording time";
    await open(worker, weeks);
    await worker.getByRole("heading", { name: "My timesheet", exact: true }).waitFor();
    await button(worker, "Log time").first().click();
    await worker.getByLabel("Activity", { exact: true }).fill("Delivery follow-up");
    await worker.getByLabel("Minutes worked", { exact: true }).fill("45");
    await button(worker, "Save time").click();
    await worker.getByText("Delivery follow-up", { exact: true }).first().waitFor();
    await screenshot(worker, "timesheets-desktop");
    await screenshot(worker, "timesheets-mobile", true);
    await button(worker, "Submit week").click();
    await worker
      .getByText(/ · Awaiting approval$/)
      .first()
      .waitFor();
  });
  await scenario("Expense intake", async () => {
    stage = "employee expense intake";
    await open(worker, expenses);
    await button(worker, "New").first().click();
    await worker.getByText("Receipt", { exact: true }).first().waitFor();
    await screenshot(worker, "expense-intake-mobile", true);
  });
  await scenario("Receipt and Finance posting", async () => {
    stage = "recognizing a receipt and posting to Finance";
    const accountPrefix = String(parseInt(suffix, 16));
    const ledger = async (name, account_type, index) =>
      create(admin, "account.account", {
        name,
        account_type,
        code: accountPrefix + index,
        company_ids: [[6, 0, [company]]],
        reconcile: account_type === "liability_payable",
      });
    const [cost, payable, clearing] = await Promise.all([
      ledger("Travel cost", "expense", 1),
      ledger("Employee payable", "liability_payable", 2),
      ledger("Expense clearing", "asset_cash", 3),
    ]);
    const journal = await create(admin, "account.journal", {
      name: "Workforce journal " + suffix,
      code: suffix.slice(0, 5).toUpperCase(),
      type: "general",
      company_id: company,
    });
    const category = await create(admin, "hr.expense.category", {
      name: "Travel " + suffix,
      company_id: company,
      journal_id: journal,
      account_id: cost,
      payable_id: payable,
      clearing_id: clearing,
      requires_receipt: true,
    });
    const companies = await rpc(admin, "res.company", "read", { ids: [company], fields: ["currency_id"] });
    const currency = companies[0].currency_id;
    const source = await browser.newPage();
    const today = new Date().toISOString().slice(0, 10);
    await source.setContent("<h1>Transit Services</h1><p>" + today + "</p><p>TOTAL 25000.00</p>");
    const receipt = await source.pdf();
    await source.close();
    const claim = await create(worker, "hr.expense", {
      name: "Customer visit " + suffix,
      category_id: category,
      employee_id: employee.employee,
      date: today,
      currency_id: Array.isArray(currency) ? currency[0] : currency,
      amount_total: 1,
      receipt: receipt.toString("base64"),
      receipt_name: "transit-receipt.pdf",
    });
    await open(worker, expenses, "?id=" + claim + "&view_type=form");
    await button(worker, "Read receipt").click();
    await button(worker, "Apply details").waitFor();
    await screenshot(worker, "receipt-review");
    await recordAction(worker, "Apply details", "hr.expense.receipt.review", "action_apply");
    const claims = await rpc(worker, "hr.expense", "read", {
      ids: [claim],
      fields: ["merchant", "amount_total"],
    });
    assert.equal(claims[0].merchant, "Transit Services");
    assert.equal(Number(claims[0].amount_total), 25000);
    await rpc(worker, "hr.expense", "action_submit", { ids: [claim] });
    active = manager;
    const expenseQueue = await xid(admin, "hr_expense", "action_queue");
    await reviewFromInbox(manager, expenseQueue, "Expense #" + claim, "Line manager", "approval-expense");
    const signed = await rpc(worker, "hr.expense", "read", { ids: [claim], fields: ["state"] });
    assert.equal(signed[0].state, "approved");
    active = accountant;
    await rpc(accountant, "hr.expense", "action_post", { ids: [claim] });
    const booked = await rpc(accountant, "hr.expense.posting", "search_read", {
      domain: [["expense_id", "=", claim]],
      fields: ["actual"],
    });
    assert.equal(
      booked.reduce((total, r) => total + Number(r.actual), 0),
      25000,
    );
  });
  await scenario("Expense analysis", async () => {
    stage = "Finance expense analysis";
    active = accountant;
    await open(accountant, analysis, "?view_type=pivot");
    await accountant.locator(".pivot-view").waitFor();
    if (!process.env.WORKFORCE_SCENARIO) await accountant.locator(".pivot-view table").waitFor();
    await open(accountant, spend);
    await accountant.locator("tr.report-line").filter({ hasText: "Posted expense" }).first().waitFor();
    await screenshot(accountant, "finance-report-desktop");
  });
  assert.equal(failures.length, 0, "Failed workflows: " + failures.join("\n"));
  console.log("Workforce browser workflows passed for employee, manager and Finance.");
} catch (error) {
  const visible = active ? (await active.locator("body").innerText()).slice(-1100) : "";
  throw new Error(stage + " · " + error.message + "\n" + visible);
} finally {
  await browser.close();
}
