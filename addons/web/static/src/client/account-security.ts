/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button, el, labelled } from "./dom.js";
import { icon } from "./icons.js";
import { mcpConnections } from "./mcp-connections.js";
import { registerFieldWidget, type WidgetEnvironment, type WidgetHandle } from "./registry.js";
import { clientLanguage, languageTag, t } from "./translate.js";
import "./account-security-i18n.js";

type Account = Pick<WidgetEnvironment, "rpc" | "context">;
interface KeyInfo {
  id: number; name: string; expired: boolean;
  created_at: string | null; last_used_at: string | null; expires_at: string | null;
}
interface Page {
  uid: number; db: string; login: string; expires_at: string; items: KeyInfo[]; next: number | null;
}
const date = (v: unknown): v is string => typeof v === "string" && Number.isFinite(Date.parse(v));
const id = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v > 0;
const local = (stamp: string) => new Date(stamp).toLocaleString(languageTag(clientLanguage()), { dateStyle: "medium", timeStyle: "short" });
function validPage(value: unknown): value is Page {
  const p = value as Page;
  return !!p && id(p.uid) && typeof p.db === "string" && !!p.db && typeof p.login === "string" && !!p.login &&
    date(p.expires_at) && Array.isArray(p.items) && p.items.length <= 50 &&
    p.items.every(k => k && id(k.id) && typeof k.name === "string" && typeof k.expired === "boolean" &&
      [k.created_at, k.expires_at, k.last_used_at].every(v => v === null || date(v))) &&
    (p.next === null || (id(p.next) && p.next === p.items.at(-1)?.id));
}

let instance = 0;
export function accountSecurity(env: Account): WidgetHandle {
  const root = el("div", undefined, "account-security");
  const actions = el("div", undefined, "account-security-actions");
  const mcp = mcpConnections(env);
  let keys: WidgetHandle | undefined;
  const prefix = "connection-" + ++instance;
  const toggle = button(t("Manage JSON-2 API keys"), () => {
    if (mcp.toggle.disabled) return;
    if (keys) { closeKeys(); return; }
    mcp.close();
    keys = keyPanel(env, busy => { toggle.disabled = mcp.toggle.disabled = busy; });
    rpcHost.append(keys.node);
    toggle.setAttribute("aria-expanded", "true");
  });
  function closeKeys() {
    if (!keys) return;
    keys.dispose(); keys = undefined;
    toggle.disabled = mcp.toggle.disabled = false;
    toggle.setAttribute("aria-expanded", "false");
  }
  toggle.prepend(icon("key"));
  toggle.setAttribute("aria-expanded", "false");
  const rpcHost = el("div");
  rpcHost.id = prefix + "-rpc";
  toggle.setAttribute("aria-controls", rpcHost.id);
  mcp.node.id = prefix + "-mcp";
  mcp.toggle.prepend(icon("network"));
  mcp.toggle.setAttribute("aria-controls", mcp.node.id);
  mcp.toggle.addEventListener("click", closeKeys);
  actions.append(toggle, mcp.toggle);
  root.append(actions, rpcHost, mcp.node);
  function close() { closeKeys(); mcp.close(); }
  window.addEventListener("pagehide", close);
  window.addEventListener("erp:session-ended", close);
  // Notebook pages stay mounted while hidden. Never retain a password or a one-time key there.
  const observer = new MutationObserver(entries => {
    if (entries.some(e => (e.target as HTMLElement).hidden)) close();
  });
  let disposed = false;
  queueMicrotask(() => {
    const page = root.closest('[role="tabpanel"]');
    if (!disposed && page) observer.observe(page, { attributes: true, attributeFilter: ["hidden"] });
  });
  return { node: root, dispose() {
    window.removeEventListener("pagehide", close);
    window.removeEventListener("erp:session-ended", close);
    disposed = true; observer.disconnect(); closeKeys(); mcp.dispose(); root.remove();
  } };
}

// A key is only ever kept in the one-time field. The password exchange cannot be replayed by the RPC client.
function keyPanel(env: Account, lock: (busy: boolean) => void): WidgetHandle {
  const panel = el("section", undefined, "rpc-keys");
  panel.setAttribute("aria-label", t("JSON-2 API keys"));
  const controller = new AbortController(), { signal } = controller;
  const status = el("p", undefined, "rpc-key-status");
  status.setAttribute("role", "status");
  const body = el("div", undefined, "rpc-key-body");
  const name = el("input"), password = el("input");
  name.maxLength = 128; name.autocomplete = "off"; name.placeholder = t("e.g. Sales integration");
  password.type = "password"; password.autocomplete = "current-password";
  panel.append(body, status);
  let secret: HTMLInputElement | undefined;
  let busy = false;
  function clear() {
    password.value = ""; name.value = "";
    if (secret) secret.value = "";
    secret = undefined;
    body.replaceChildren();
  }
  function notice(text = "", error = false) {
    status.textContent = text; status.classList.toggle("field-error", error);
  }
  function pending(value: boolean) {
    busy = value; lock(value);
    for (const control of body.querySelectorAll<HTMLInputElement | HTMLButtonElement>("button,input")) control.disabled = value;
  }
  const pages: (number | null)[] = [null];
  async function load(message = "", error = false) {
    clear(); notice(t("Loading API keys…"));
    const before = pages.at(-1);
    try {
      const data = await env.rpc.call("res.users", "erp_rpc_keys", { ...(before ? { before } : {}), context: env.context },
        { background: true, signal });
      if (signal.aborted) return;
      if (!validPage(data)) throw new Error();
      if (!data.items.length && pages.length > 1) { pages.pop(); return void load(message, error); }
      inventory(data); notice(message, error);
    } catch {
      if (signal.aborted) return;
      notice([message, t("Could not load API keys. Reload the list to check their status.")].filter(Boolean).join(" "), true);
      body.append(button(t("Reload"), () => void load()));
    }
  }
  function inventory(page: Page) {
    const header = el("div", undefined, "rpc-key-header");
    const add = button(t("New API key"), () => edit(page), "primary");
    header.append(el("strong", t("JSON-2 API keys")), add);
    const list = el("ul", undefined, "rpc-key-list");
    for (const key of page.items) {
      const row = el("li"), detail = el("div");
      detail.append(el("strong", key.name), el("span", [
        key.created_at && t("Created {date}", { date: local(key.created_at) }),
        key.last_used_at ? t("Last used {date}", { date: local(key.last_used_at) }) : t("Never used"),
        key.expired ? t("Expired") : key.expires_at ? t("Expires {date}", { date: local(key.expires_at) }) : t("No expiry"),
      ].filter(Boolean).join(" · ")));
      const revoke = button(t("Revoke"), () => confirmKey(key, page));
      revoke.setAttribute("aria-label", t("Revoke {name}", { name: key.name }));
      row.append(detail, revoke); list.append(row);
    }
    body.append(header);
    if (page.items.length) body.append(list);
    else body.append(el("p", t("No personal API keys yet. Create a key to connect an integration to this account.")));
    const nav = el("div", undefined, "rpc-key-actions");
    if (pages.length > 1) nav.append(button(t("Previous"), () => { pages.pop(); void load(); }));
    if (page.next !== null) nav.append(button(t("Next"), () => { pages.push(page.next); void load(); }));
    if (nav.childElementCount) body.append(nav);
    const help = el("details");
    help.append(el("summary", t("Connection details")), el("pre", [
      "POST " + location.origin + "/erp/json/2/<model>/<method>",
      "X-ERP-Database: " + page.db, "Authorization: Bearer <API_KEY>", "Content-Type: application/json",
    ].join("\n")));
    body.append(help);
  }
  function confirmKey(key: KeyInfo, page: Page) {
    clear(); notice();
    const cancel = button(t("Cancel"), () => {
      clear(); inventory(page);
      body.querySelectorAll<HTMLButtonElement>("li button").item(page.items.indexOf(key))?.focus();
    });
    const confirm = button(t("Revoke key"), async () => {
      if (busy) return;
      pending(true);
      let revoked = false;
      try {
        revoked = await env.rpc.call("res.users", "erp_revoke_rpc_key", { key_id: key.id, context: env.context }, { write: true }) === true;
      } catch { /* A lost reply requires a fresh list, never a second automatic revoke. */ }
      if (signal.aborted) return;
      pending(false);
      await load(revoked ? t("API key revoked.") : t("Revocation was not confirmed. Check the updated list."), !revoked);
    }, "danger");
    const controls = el("div", undefined, "rpc-key-actions");
    controls.append(confirm, cancel);
    body.append(el("strong", t("Revoke {name}?", { name: key.name })),
      el("p", t("Integrations using this key will lose access immediately.")), controls);
    cancel.focus();
  }
  function edit(page: Page) {
    clear(); notice();
    const create = button(t("Create API key"), () => void issue(page), "primary");
    const cancel = button(t("Cancel"), () => { clear(); notice(); inventory(page); body.querySelector("button")?.focus(); });
    const form = el("div", undefined, "rpc-key-fields");
    form.append(labelled(t("Key name"), name), labelled(t("Current password"), password));
    form.addEventListener("keydown", event => {
      if (event.key === "Enter" && !event.isComposing) { event.preventDefault(); event.stopPropagation(); create.click(); }
    });
    const controls = el("div", undefined, "rpc-key-actions"); controls.append(create, cancel);
    body.append(el("strong", t("New API key")), el("p", t("This key can read and change records wherever your account has permission.")),
      form, el("small", t("Expires {date}", { date: local(page.expires_at) })), controls);
    name.focus();
  }
  async function issue(page: Page) {
    if (busy) return;
    const label = name.value.trim();
    if (!label || new TextEncoder().encode(label).length > 128) {
      notice(t("Enter a key name of up to 128 bytes."), true); name.focus(); return;
    }
    if (!password.value) { notice(t("Enter your current password."), true); password.focus(); return; }
    const payload = JSON.stringify({ db: page.db, login: page.login, device_name: label, password: password.value, audience: "rpc" });
    password.value = ""; pending(true); notice(t("Creating API key…"));
    try {
      const response = await fetch("/erp/session/api-key", { method: "POST", body: payload, signal,
        credentials: "omit", redirect: "error", cache: "no-store", headers: { "Content-Type": "application/json", Accept: "application/json" } });
      if (signal.aborted) return;
      if (response.status >= 400 && response.status < 500) {
        const detail = await response.json().catch(() => null) as { error?: unknown } | null;
        if (signal.aborted) return;
        const reason = typeof detail?.error === "string" ? detail.error : "";
        notice(response.status === 401 ? t("Check your password and try again.") :
          response.status === 429 ? t("Too many attempts. Wait before trying again.") :
          reason.startsWith("This account requires a second") ? t("This account requires a second sign-in step. Password-based key creation is unavailable.") :
          reason.startsWith("Limit of ") ? t("API key limit reached. Revoke an unused key first.") :
          t("API key creation was refused. Check the account policy with your administrator."), true);
        pending(false); password.focus(); return;
      }
      if (!response.ok) throw new Error();
      const result = await response.json() as { api_key?: unknown; expires_at?: unknown; uid?: unknown };
      if (signal.aborted) return;
      if (typeof result.api_key !== "string" || !result.api_key || result.uid !== page.uid || !date(result.expires_at)) throw new Error();
      pending(false); clear(); notice(); reveal(result.api_key, result.expires_at);
    } catch {
      if (signal.aborted) return;
      pending(false); pages.splice(1);
      await load(t("Creation was not confirmed. Check the list and revoke any key you could not copy before trying again."), true);
    }
  }
  function reveal(value: string, expires: string) {
    const field = el("input"); field.type = "password"; field.readOnly = true; field.autocomplete = "off";
    field.value = value; secret = field;
    const copy = button(t("Copy key"), async () => {
      try {
        await navigator.clipboard.writeText(field.value);
        if (secret === field) notice(t("API key copied."));
      } catch {
        if (secret !== field) return;
        field.type = "text"; field.focus(); field.select();
        notice(t("Clipboard unavailable. Copy the selected key manually."));
      }
    }, "primary");
    const done = button(t("Done"), () => { pages.splice(1); void load(); });
    const controls = el("div", undefined, "rpc-key-actions"); controls.append(copy, done);
    body.append(el("strong", t("Save your API key now")), el("p", t("Copy this key to a secure location before leaving this screen. It will not be shown again.")),
      labelled(t("One-time API key"), field), el("small", t("Expires {date}", { date: local(expires) })), controls);
    copy.focus();
  }
  void load();
  return { node: panel, dispose() { controller.abort(); clear(); panel.remove(); } };
}
registerFieldWidget("web.account_security", { kinds: ["char"], render: accountSecurity });
