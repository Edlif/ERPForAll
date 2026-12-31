/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { afterEach, expect, test, vi } from "vitest";
import { accountSecurity } from "../src/client/account-security.js";
import type { RpcClient } from "../src/client/transport.js";
import { setClientLanguage } from "../src/client/translate.js";

const expires_at = "2027-07-16T07:08:09Z";
const item = { id: 7, name: "Contoh", expires_at, created_at: "2026-07-16T07:08:09Z", last_used_at: null, expired: false };
const page = { db: "sample", uid: 24, login: "reader", expires_at, items: [item], next: null };
const issued = () => Response.json({ uid: page.uid, expires_at, api_key: crypto.randomUUID() });
function fixture() {
  const call = vi.fn(async (_: string, method: string, _args: Record<string, unknown>): Promise<unknown> => {
    if (method === "erp_rpc_keys") return page;
    if (method === "erp_mcp_connections") return { ...page, companies: [], items: [] };
    throw new Error("Unexpected operation");
  });
  const view = accountSecurity({ rpc: { call } as unknown as RpcClient, context: {} });
  const tab = document.createElement("div"); tab.setAttribute("role", "tabpanel");
  tab.append(view.node); document.body.append(tab);
  const click = (label: string) => {
    const button = [...view.node.querySelectorAll("button")].find(b =>
      (b.getAttribute("aria-label") ?? b.textContent) === label && !b.closest("[hidden]"));
    if (!button) throw new Error("Missing button " + label);
    button.click();
  };
  const field = (label: string) => [...view.node.querySelectorAll("label")].find(l => l.textContent === label)!.querySelector("input")!;
  const ready = () => vi.waitFor(() => expect(view.node.textContent).toContain("New API key"));
  async function edit() {
    click("Manage JSON-2 API keys"); await ready(); click("New API key");
    field("Key name").value = "  Integration  "; field("Current password").value = crypto.randomUUID();
  }
  return { ...view, click, ready, field, edit, call, tab };
}
afterEach(() => { document.body.replaceChildren(); setClientLanguage("en_US"); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

test("create is session-bound, sent once outside RPC and cleared on switching to MCP", async () => {
  const v = fixture();
  expect(v.call).not.toHaveBeenCalled();
  const request = vi.fn(async (_path: string, _options: RequestInit) => issued());
  vi.stubGlobal("fetch", request);
  await v.edit();
  const password = v.field("Current password");
  password.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  v.click("Create API key");
  expect(password.value.length).toBe(0);
  await vi.waitFor(() => expect(v.field("One-time API key").value.length > 0).toBe(true));
  expect(request).toHaveBeenCalledTimes(1);
  const [path, options] = request.mock.calls[0]!;
  expect(path).toBe("/erp/session/api-key");
  expect([options.method, options.redirect, options.credentials, options.cache]).toEqual(["POST", "error", "omit", "no-store"]);
  const { password: submitted, ...metadata } = JSON.parse(String(options.body));
  expect(metadata).toEqual({ db: page.db, login: page.login, device_name: "Integration", audience: "rpc" });
  expect(!!submitted).toBe(true);
  const secret = v.field("One-time API key");
  expect([secret.type, secret.readOnly]).toEqual(["password", true]);
  expect([secret.value, submitted].some(s => v.node.outerHTML.includes(s) || JSON.stringify(v.call.mock.calls).includes(s))).toBe(false);
  v.click("Manage MCP connections");
  expect(secret.value.length).toBe(0);
  expect(v.node.querySelector(".rpc-keys")).toBeNull();
  await vi.waitFor(() => expect(v.node.textContent).toContain("No MCP connections."));
  v.dispose();
});

test("a hidden notebook page or disposed dialog cannot retain or reveal delayed credentials", async () => {
  for (const action of ["hide", "dispose"]) {
    const v = fixture();
    let resolve!: (r: Response) => void;
    vi.stubGlobal("fetch", () => new Promise<Response>(r => { resolve = r; }));
    await v.edit(); const pw = v.field("Current password"); v.click("Create API key");
    if (action === "hide") v.tab.hidden = true; else v.dispose();
    resolve(issued()); await new Promise(r => setTimeout(r, 0));
    expect(pw.value.length).toBe(0);
    expect(v.node.querySelector(".rpc-keys")).toBeNull();
    if (action === "hide") v.dispose();
  }
});

test.each([["wrong account", () => Response.json({ uid: 99, expires_at, api_key: crypto.randomUUID() })],
  ["truncated response", () => new Response("{")], ["lost response", () => { throw new TypeError(); }]] as const)(
  "unconfirmed creation refreshes inventory without replay or disclosure after %s", async (_, response) => {
    const v = fixture(); const request = vi.fn(response); vi.stubGlobal("fetch", request);
    await v.edit(); v.click("Create API key");
    await vi.waitFor(() => expect(v.node.textContent).toContain("Creation was not confirmed"));
    expect(v.node.querySelector(".rpc-keys input")).toBeNull();
    expect(v.call.mock.calls.map(x => x[1])).toEqual(["erp_rpc_keys", "erp_rpc_keys"]);
    expect(request).toHaveBeenCalledTimes(1); v.dispose();
  });

test("UTF-8 length, password and rejection messages never echo an error response", async () => {
  const v = fixture();
  const request = vi.fn(async () => Response.json({ error: "private text" }, { status: 401 }));
  vi.stubGlobal("fetch", request);
  await v.edit(); const label = v.field("Key name"), pw = v.field("Current password");
  label.value = "界".repeat(43); v.click("Create API key"); expect(document.activeElement === label).toBe(true);
  label.value = "Sample"; pw.value = ""; v.click("Create API key"); expect(document.activeElement === pw).toBe(true);
  expect(request).not.toHaveBeenCalled();
  pw.value = crypto.randomUUID(); v.click("Create API key");
  await vi.waitFor(() => expect(v.node.textContent).toContain("Check your password"));
  expect(v.node.textContent).not.toContain("private text"); expect(pw.value.length).toBe(0);
  v.dispose();
});

test("list failure is explicit and pagination keeps expired keys revocable without the secret", async () => {
  const v = fixture();
  v.call.mockResolvedValueOnce({ ...page, next: -1 }).mockResolvedValueOnce({ ...page, next: item.id })
    .mockResolvedValueOnce({ ...page, items: [{ ...item, id: 2, expired: true }] });
  v.click("Manage JSON-2 API keys"); await vi.waitFor(() => expect(v.node.textContent).toContain("Could not load"));
  v.click("Reload"); await v.ready(); v.click("Next"); await v.ready();
  expect(v.call.mock.calls.at(-1)?.[2]).toEqual({ before: item.id, context: {} });
  expect(v.node.textContent).toContain("Expired");
  v.click("Revoke Contoh"); v.click("Cancel"); expect(v.call).toHaveBeenCalledTimes(3);
  v.call.mockRejectedValueOnce(new Error("untrusted")).mockResolvedValueOnce({ ...page, items: [] });
  v.click("Revoke Contoh"); v.click("Revoke key"); v.click("Revoke key");
  await vi.waitFor(() => expect(v.node.textContent).toContain("Revocation was not confirmed"));
  expect(v.call.mock.calls.filter(c => c[1] === "erp_revoke_rpc_key").map(c => c[2])).toEqual([{ key_id: 2, context: {} }]);
  expect(v.node.textContent).not.toContain("untrusted");
  expect(v.node.textContent).not.toContain("Previous"); v.dispose();
});

test("Indonesian controls use the account language", async () => {
  setClientLanguage("id_ID");
  const v = fixture(); v.click("Kelola kunci API JSON-2");
  await vi.waitFor(() => expect(v.node.textContent).toContain("Kunci API baru"));
  v.click("Cabut Contoh"); expect(v.node.textContent).toContain("Cabut kunci"); v.dispose();
});

test.each(["pagehide", "erp:session-ended"])("%s erases a displayed API key", async event => {
  const v = fixture(); vi.stubGlobal("fetch", async () => issued());
  await v.edit(); v.click("Create API key");
  await vi.waitFor(() => expect(v.field("One-time API key").value.length > 0).toBe(true));
  const secret = v.field("One-time API key");
  window.dispatchEvent(new Event(event));
  expect(secret.value.length).toBe(0);
  expect(v.node.querySelector(".rpc-keys")).toBeNull();
  v.dispose();
});

test("switching away clears MCP metadata and a failed reload cannot mint from stale account details", async () => {
  const v = fixture(); v.click("Manage MCP connections");
  await vi.waitFor(() => expect(v.node.textContent).toContain("No MCP connections."));
  v.click("Manage JSON-2 API keys"); await v.ready();
  v.call.mockRejectedValueOnce(new Error("List unavailable"));
  v.click("Manage MCP connections");
  await vi.waitFor(() => expect(v.node.textContent).toContain("List unavailable"));
  expect(v.node.querySelector(".mcp-list")!.childElementCount).toBe(0);
  expect(v.node.querySelector<HTMLButtonElement>(".mcp-panel > button")!.disabled).toBe(true);
  v.dispose();
});
