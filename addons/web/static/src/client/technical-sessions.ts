/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button, choose, el } from "./dom.js";
import { operatorFacts, operatorPanel } from "./operator-panel.js";
import { array, object, text } from "./metadata.js";
import { registerClientAction, registerFieldWidget, type ClientActionEnvironment } from "./registry.js";
import { ClientError } from "./transport.js";

const MODEL = "res.users";
const METHOD = "erp_technical_sessions";
const fields = [
  ["created", "Signed in"], ["last_seen", "Last seen"], ["expires", "Expires"],
] as const;

async function technicalSessions(environment: ClientActionEnvironment) {
  const { host, rpc, run, notice } = environment;
  const surface = el("div");
  host.append(surface);
  let disposed = false;
  let reading = 0;
  const lifetime = new AbortController();
  const date = new Intl.DateTimeFormat(environment.editorLocale.lang.replace("_", "-"), {
    dateStyle: "medium", timeStyle: "short", timeZone: environment.editorLocale.tz,
  });
  const format = (value: unknown): string => date.format(new Date(text(value, "session time")));
  const read = async (args: Record<string, string>) =>
    object(await rpc.call(MODEL, METHOD, args), "browser sessions");
  const trust = (session: Record<string, unknown>): string => {
    const trusted = session["trusted"];
    if (typeof trusted !== "boolean") throw new ClientError("server", "Browser session is missing its trusted-device status.");
    return trusted ? "Trusted" : "Untrusted";
  };
  const browser = (agent: unknown): string => {
    if (!agent) return "Unavailable";
    const raw = text(agent, "browser");
    const match = /(?:Edg(?:e|A|iOS)?|OPR)\/[\d.]+/.exec(raw)
      ?? /(?:Firefox|FxiOS|Chromium|Chrome|CriOS|Safari)\/[\d.]+/.exec(raw);
    if (!match) return raw;
    const family = match[0].split("/")[0]!;
    if (family.startsWith("Edg")) return "Edge";
    return ({ OPR: "Opera", FxiOS: "Firefox", CriOS: "Chrome" })[family] ?? family;
  };

  const list = async (cursor?: string, previous: string[] = []): Promise<void> => {
    const current = ++reading;
    const data = await read(cursor === undefined ? {} : { cursor });
    if (disposed || current !== reading) return;
    const next = data["next"] === null ? null : text(data["next"], "session page cursor");
    const sessions = array(data["sessions"], "browser sessions");
    const { workspace, panel: section, header: bar } = operatorPanel("Active browser sessions", "monitor");
    bar.append(el("span", environment.editorLocale.tz, "operator-meta"));
    if (sessions.length === 0) section.append(el("p", "No active browser sessions.", "operator-empty"));
    else {
      const table = el("table", undefined, "session-inventory");
      table.setAttribute("aria-label", "Active browser sessions");
      const header = el("tr");
      for (const label of ["User", "Browser", "Signed in", "Last seen", "Device trust"]) {
        const cell = el("th", label);
        cell.scope = "col";
        header.append(cell);
      }
      const head = el("thead");
      head.append(header);
      const body = el("tbody");
      for (const item of sessions) {
        const session = object(item, "browser session");
        const id = text(session["id"], "session identifier");
        const user = text(session["user"], "session user");
        const row = el("tr");
        const userCell = el("td");
        userCell.append(button(user, () => run(() => detail(id, () => list(cursor, previous))), "link technical-session-open"));
        const state = trust(session);
        const trustCell = el("td");
        trustCell.append(el("span", state, session["trusted"] ? "operator-state trusted" : "operator-state"));
        row.append(userCell, el("td", browser(session["agent"])), el("td", format(session["created"])), el("td", format(session["last_seen"])), trustCell);
        body.append(row);
      }
      table.append(head, body);
      section.append(table);
    }
    const pager = el("footer", undefined, "operator-actions");
    const count = sessions.length;
    pager.append(el("span", `Page ${previous.length + 1} · ${count} ${count === 1 ? "session" : "sessions"}`, "operator-meta"));
    if (previous.length > 0) {
      const before = previous.at(-1);
      pager.append(button("Previous", () => run(() => list(before || undefined, previous.slice(0, -1)))));
    }
    if (next) pager.append(button("Next", () => run(() => list(next, [...previous, cursor ?? ""]))));
    if (sessions.length || previous.length || next) section.append(pager);
    surface.replaceChildren(workspace);
  };

  const detail = async (id: string, back: () => Promise<void>): Promise<void> => {
    const current = ++reading;
    const data = await read({ session: id });
    if (disposed || current !== reading) return;
    const session = object(array(data["sessions"], "browser sessions")[0], "browser session");
    if (session["id"] !== id) throw new ClientError("server", "Returned browser session does not match the selected session.");
    const user = text(session["user"], "session user");
    const { workspace, panel: section, header: bar, heading } = operatorPanel(user, "user-round");
    section.classList.add("technical-session-detail");
    bar.append(el("span", environment.editorLocale.tz, "operator-meta"));
    heading.tabIndex = -1;
    const details = operatorFacts([
      ...fields.map(([key, label]) => [label, format(session[key])] as const),
      ["Trusted device", trust(session)], ["Browser", session["agent"] === null ? "Unavailable" : text(session["agent"], "browser")],
    ]);
    const controls = el("div", undefined, "operator-actions");
    const revoke = button("End Session", () => run(async () => {
      revoke.disabled = true;
      try {
        if (await choose("End browser session?", `${user} will need to sign in again on this device.`, ["End Session", "Cancel"], lifetime.signal) !== "End Session") return;
        const ended = await rpc.call(MODEL, "erp_revoke_technical_session", { session: id }, { write: true });
        if (disposed) return;
        notice(ended === true ? "Browser session ended." : "This browser session has already ended.");
        await back();
      } finally {
        revoke.disabled = false;
      }
    }), "danger");
    controls.append(button("Back to Sessions", () => run(back)), revoke);
    section.append(details, controls);
    surface.replaceChildren(workspace);
    heading.focus();
  };

  await list();
  return { dispose() { disposed = true; lifetime.abort(); } };
}

registerClientAction("base.technical_sessions", { create: technicalSessions });

registerFieldWidget("technical_attachment", {
  kinds: ["char"],
  render({ model, value, values }) {
    const node = el("span", typeof value === "string" ? value : "");
    const id = values?.["id"];
    if (model === "ir.attachment" && values?.["type"] === "binary" && typeof id === "number" && Number.isSafeInteger(id) && id > 0) {
      const link = el("a", "Download", "technical-attachment-download");
      link.href = `/erp/content/${id}?download=true`;
      link.download = "";
      node.append(link);
    }
    return { node, dispose() {} };
  },
});
