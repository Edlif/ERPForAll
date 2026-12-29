/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// Disposable native tenant, enabled programmatic issuance, ordinary employee credentials on stdin.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { chromium } from "playwright";
import "./browser-utc.mjs";
let input = "";
for await (const chunk of process.stdin) input += chunk;
const { origin, login, password } = JSON.parse(input);
input = "";
const browser = await chromium.launch({ headless: true,
  executablePath: process.env.CHROME_BIN ?? (process.platform === "darwin" ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" : "/usr/bin/google-chrome") });
const context = await browser.newContext();
const page = await context.newPage();
page.setDefaultTimeout(20000);
let phase = "login";
try {
  // Clipboard is private to this browser fixture. Nothing reaches the host clipboard or logs.
  await page.addInitScript(() => {
    let last = "";
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async v => { last = v; } } });
    window.checkCopied = value => value === last && last.length > 0;
    window.copiedKeyGone = () => last.length > 0 && !document.body.innerHTML.includes(last) &&
      ![...document.querySelectorAll("input,textarea")].some(node => node.value.includes(last));
    window.clearCopied = () => { last = ""; };
  });
  await page.goto(origin + "/erp/login");
  await page.locator('input[name="login"]').fill(login);
  await page.locator('input[name="password"]').fill(password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await page.locator("[data-client-content]").waitFor();
  const account = page.getByRole("dialog", { name: "My Preferences" });
  const mcp = account.locator(".mcp-connections");
  const keys = account.locator(".rpc-keys");
  async function security() {
    phase = "open account menu";
    await page.locator(".user-button").click();
    phase = "choose preferences";
    await page.getByRole("menuitem", { name: /my preferences/i }).click();
    phase = "choose account security";
    await account.getByRole("tab", { name: "Account Security" }).click();
  }
  async function preferences() {
    await security();
    phase = "load connections";
    await account.getByRole("button", { name: "Manage MCP connections" }).click();
    await account.getByRole("button", { name: "New MCP connection" }).waitFor();
  }
  phase = "open preferences";
  await preferences();
  phase = "server and example";
  await account.getByRole("button", { name: "Copy server URL" }).click();
  assert.ok(await page.evaluate(() => window.checkCopied(location.origin + "/erp/mcp")));
  await account.getByRole("button", { name: "Copy configuration" }).click();
  assert.ok(await mcp.locator(".mcp-panel pre").evaluate(node => window.checkCopied(node.textContent) && node.textContent.includes("<MCP_TOKEN>")));
  phase = "write access without a scope";
  await page.setViewportSize({ width: 375, height: 812 });
  await account.getByRole("button", { name: "New MCP connection" }).click();
  await account.getByRole("combobox", { name: /Access/ }).selectOption("write");
  const review = account.getByRole("button", { name: "Review access" });
  await review.click();
  const problem = mcp.locator(".mcp-problem"), models = mcp.getByLabel("Models", {exact:true});
  assert.equal(await problem.textContent(), "Specify models and methods for write access.");
  assert.ok(await models.evaluate(node => node === document.activeElement && node.getAttribute("aria-invalid") === "true"));
  const [pressed, message] = [await review.boundingBox(), await problem.boundingBox()];
  assert.ok(message.y >= pressed.y + pressed.height && message.y - pressed.y - pressed.height < 24);
  assert.ok(await mcp.locator(".mcp-editor").evaluate(node => node.scrollWidth <= node.clientWidth));
  phase = "review write access";
  await models.fill("res.partner");
  await account.getByLabel("Connection name").fill("Reviewed only");
  await account.getByRole("button", { name: "All standard methods" }).click();
  await review.click();
  await account.getByText("Remove unavailable operations before connecting.", {exact:true}).waitFor();
  assert.ok(await account.getByLabel("Methods", {exact:true}).evaluate(node => node === document.activeElement && node.getAttribute("aria-invalid") === "true"));
  assert.equal(await account.getByLabel("Confirm your ERP password").isVisible(), false);
  phase = "review a permitted list";
  await account.getByRole("group", { name: "Fill in methods" }).getByRole("button", { name: "Read only" }).click();
  await page.keyboard.press("Enter");
  await account.getByText("Step 2 of 2: confirm your ERP password and create the connection", {exact:true}).waitFor();
  assert.ok(await account.getByLabel("Confirm your ERP password").evaluate(node => node === document.activeElement));
  assert.equal(await mcp.locator(".mcp-editor").getByText(/^res\.partner\.\w+ · Read only$/).count(), 6);
  assert.ok(await mcp.locator(".mcp-editor").evaluate(node => node.scrollWidth <= node.clientWidth));
  await mcp.locator(".mcp-editor").getByRole("button", { name: "Cancel" }).click();
  await page.setViewportSize({ width: 1280, height: 720 });
  const name = "Browser acceptance " + randomUUID().slice(0, 8);
  await account.getByRole("button", { name: "New MCP connection" }).click();
  phase = "connection name";
  await account.getByLabel("Connection name").fill(name);
  phase = "read-only default";
  assert.equal(await account.getByRole("combobox", { name: /Access/ }).inputValue(), "read");
  phase = "open scope options";
  await account.getByText("Restrict models and methods", {exact:true}).click();
  phase = "choose scope";
  await account.getByLabel("Models", {exact:true}).fill("res.partner");
  await account.getByLabel("Methods", {exact:true}).fill("search_read");
  phase = "confirm identity";
  await account.getByLabel("Confirm your ERP password").fill(password);
  phase = "create connection";
  const response = page.waitForResponse(r => r.url().endsWith("/erp/session/api-key"));
  await account.getByRole("button", { name: "Create connection" }).click();
  assert.equal((await response).status(), 200);
  const once = account.getByLabel("One-time token");
  await once.waitFor();
  await account.getByRole("button", { name: "Copy token" }).click();
  assert.ok(await once.evaluate(node => window.checkCopied(node.value)));
  let bearer = await once.inputValue();
  phase = "check token";
  await account.getByRole("button", { name: "Check connection" }).click();
  await account.getByText("Connection verified. No business records changed.", { exact: true }).waitFor();
  const ping = async () => {
    const r = await fetch(origin + "/erp/mcp", { method: "POST", headers: {
      Authorization: "Bearer " + bearer, "Content-Type": "application/json" },
      body: JSON.stringify({ jsonrpc:"2.0",id:1,method:"ping" }) });
    return r.status;
  };
  assert.equal(await ping(),200);
  await page.evaluate(() => window.clearCopied());
  await mcp.getByRole("button", { name: "Done" }).click();

  // Keep a live MCP connection around to check the two inventories and revocations are independent.
  const keyButton = label => keys.getByRole("button", { name: label, exact: true });
  const keyName = "JSON-2 browser " + randomUUID().slice(0, 8);
  const keyField = keys.getByLabel("One-time API key", { exact: true });
  const keyRow = keys.locator("li").filter({ hasText: keyName });
  const fits = () => keys.evaluate(node => node.scrollWidth <= node.clientWidth &&
    node.getBoundingClientRect().left >= 0 && node.getBoundingClientRect().right <= innerWidth);
  phase = "open JSON-2 keys on a narrow screen";
  await page.setViewportSize({ width: 375, height: 812 });
  await account.getByRole("button", { name: "Manage JSON-2 API keys" }).click();
  await keyButton("New API key").click();
  await keys.getByLabel("Key name", { exact: true }).fill(keyName);
  await keys.getByLabel("Current password", { exact: true }).fill(password);
  assert.ok(await fits());
  phase = "create JSON-2 API key";
  const [created] = await Promise.all([
    page.waitForResponse(r => r.url().endsWith("/erp/session/api-key")),
    keyButton("Create API key").click()
  ]);
  assert.equal(created.status(), 200);
  assert.equal(created.headers()["cache-control"], "no-store");
  await keyField.waitFor();
  assert.ok(await keyField.evaluate(node => node.readOnly && node.type === "password" && node.value.length > 0));
  assert.ok(await fits());
  phase = "copy and dismiss JSON-2 API key";
  await keyButton("Copy key").click();
  assert.ok(await keyField.evaluate(node => window.checkCopied(node.value)));
  let apiKey = await keyField.inputValue();
  await keyButton("Done").click();
  await keyField.waitFor({ state: "hidden" });
  assert.ok(await page.evaluate(() => window.copiedKeyGone()));

  // Node's fetch has no browser session cookie. Only this key can authorize the request.
  const countStatus = async () => {
    const result = await fetch(origin + "/erp/json/2/res.partner/search_count", {
      method: "POST", redirect: "error", headers: { Authorization: "Bearer " + apiKey, "Content-Type": "application/json" },
      body: JSON.stringify({ domain: [] })
    });
    if (result.ok) {
      const count = await result.json();
      assert.ok(Number.isSafeInteger(count) && count >= 0);
    }
    return result.status;
  };
  phase = "authorize JSON-2 search_count";
  assert.equal(await countStatus(), 200);
  await account.locator(".wizard-footer").getByRole("button", { name: "Cancel" }).click();
  await security();
  phase = "reopen JSON-2 key inventory";
  const [listed] = await Promise.all([
    page.waitForResponse(r => r.url().endsWith("/res.users/erp_rpc_keys")),
    account.getByRole("button", { name: "Manage JSON-2 API keys" }).click()
  ]);
  assert.equal(listed.status(), 200);
  const inventory = await listed.json();
  const matches = inventory.items.filter(item => item.name === keyName);
  assert.ok(matches.length === 1 && Number.isSafeInteger(matches[0].id) && matches[0].id > 0 && !matches[0].expired);
  assert.ok(!inventory.items.some(item => item.name === name) && !JSON.stringify(inventory).includes(apiKey));
  assert.ok(await keyRow.locator("strong").textContent() === keyName);
  assert.ok(await fits());
  assert.equal(await keyField.count(), 0);
  assert.ok(await page.evaluate(() => window.copiedKeyGone()));
  await page.evaluate(() => window.clearCopied());
  phase = "revoke JSON-2 key by ID";
  await keyButton("Revoke " + keyName).click();
  const [revoked] = await Promise.all([
    page.waitForResponse(r => r.url().endsWith("/res.users/erp_revoke_rpc_key")),
    keyButton("Revoke key").click()
  ]);
  assert.equal(revoked.status(), 200);
  assert.ok(revoked.request().postDataJSON().key_id === matches[0].id && await revoked.json() === true);
  await keyRow.waitFor({ state: "detached" });
  phase = "reject revoked JSON-2 key and retain MCP access";
  assert.equal(await countStatus(), 401);
  apiKey = "";
  assert.equal(await ping(), 200);
  await page.setViewportSize({ width: 1280, height: 720 });
  await account.locator(".wizard-footer").getByRole("button", { name: "Cancel" }).click();
  phase = "reopen";
  await preferences();
  await account.getByRole("button", { name: "Revoke " + name, exact:true }).waitFor();
  assert.equal(await once.count(),0);
  await mcp.locator(".mcp-list li").filter({ hasText: name }).getByText(/Recent activity/).click();
  await mcp.locator(".mcp-list").getByText(/ping/).first().waitFor();
  assert.ok(await account.evaluate((node, token) => !node.textContent.includes(token) && ![...node.querySelectorAll("input")].some(i => i.value === token), bearer));
  phase = "revoke";
  await account.getByRole("button", { name: "Revoke " + name, exact:true }).click();
  await account.getByRole("button", { name:"Confirm revocation" }).click();
  await account.getByText("Revoked " + name + ".", {exact:true}).waitFor();
  assert.equal(await ping(),401); bearer = "";
  process.stdout.write("MCP and JSON-2 browser lifecycles passed, including one-time copy, inventory isolation and immediate revocation.\n");
} catch {
  // Some Playwright errors include the full inputs or request headers.
  throw new Error("Account security browser lifecycle failed at " + phase);
} finally {
  await browser.close();
}
