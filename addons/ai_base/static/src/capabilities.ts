/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import {
  button, el as node, icon,
  type ClientActionEnvironment,
  type ClientActionHandle,
} from "@erpforall/client";

type Kind = "tool" | "skill";
type Mode = "inherit" | "enabled" | "disabled";
interface Definition {
  key: string;
  name: string;
  description: string;
  effect: string;
  target: string;
  version: number;
}
interface Item extends Definition {
  source: string;
  enabled: boolean;
  default_enabled: boolean;
  override_mode: Mode;
  draft_version?: number;
  read_models?: string[];
  tools?: string[];
  phrases?: string[];
}
interface AuditEvent {
  version: number;
  action: string;
  at: string;
  actor_id: number;
  company_id: number | null;
  default_enabled: boolean;
  override_mode: Mode;
}
const primary = "erp-button erp-button-primary";
const secondary = "erp-button erp-button-normal";

function displayName(item: Item): string {
  if (item.source !== "builtin" || item.name !== item.key) return item.name;
  const method = item.key.split(".").at(-1) ?? item.key;
  const words = method.replace(/^action_/, "").replace(/[_-]/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function stateBadge(item: Item) {
  const text = !item.version ? "Draft" : item.enabled ? "Enabled" : "Disabled";
  return node("span", text, "status-badge " + (!item.version ? "dirty" : item.enabled ? "saved" : "archived"));
}

function labelled(caption: string, input: HTMLElement) {
  const label = node("label", undefined, "field-label");
  label.append(node("span", caption), input);
  return label;
}
export async function capabilities(
  env: ClientActionEnvironment,
  kind: Kind,
): Promise<ClientActionHandle> {
  const company = env.currentCompanyId;
  if (!company) throw new Error("Select a company to manage AI settings.");
  const companyName =
    env.companies.find((c) => c.id === company)?.name ?? String(company);
  const rpc = <T>(method: string, args: Record<string, unknown> = {}) =>
    env.rpc.call("ai.capability", method, {
      kind,
      ...args,
      context: { allowed_company_ids: [company] },
    }) as Promise<T>;
  const plural = kind === "tool" ? "Tools" : "Skills";
  const root = node("section", undefined, "ai-cap-settings");
  const list = node("div", undefined, "table-scroll list-results");
  const table = node("table", undefined, "list-table ai-cap-table");
  table.setAttribute("aria-label", plural);
  const headers = table.createTHead().insertRow();
  for (const text of ["Name", "Technical name", "Source", "Status"]) {
    const th = node("th", text);
    th.scope = "col";
    headers.append(th);
  }
  const body = table.createTBody();
  list.append(table);
  const viewport = node("div", undefined, "form-viewport");
  const detail = node("article", undefined, "content-sheet ai-cap-detail");
  viewport.append(detail);
  const status = node("p", undefined, "ai-cap-status");
  status.setAttribute("role", "status");
  const search = node("input", undefined, "addons-search");
  search.type = "search";
  search.placeholder = "Search " + plural.toLowerCase();
  search.setAttribute("aria-label", search.placeholder);
  const searchBox = node("label", undefined, "addons-search-box");
  searchBox.append(icon("search"), search);
  const counter = node("span", undefined, "pager-count");
  counter.setAttribute("aria-live", "polite");
  const upload = button("Import " + kind, importer, primary);
  const back = button("Back to " + plural.toLowerCase(), () => {
    showList();
    const previous = Array.from(body.querySelectorAll("button")).find(link => link.dataset["key"] === selected);
    (previous ?? upload).focus();
  }, secondary);
  back.prepend(icon("chevron-left"));
  const searchSlot = env.panel.querySelector("[data-control-search]");
  const toolsSlot = env.panel.querySelector("[data-control-tools]");
  if (!searchSlot || !toolsSlot) throw new Error("The ERP control panel is missing its catalog slots.");

  let items: Item[] = [],
    selected = "",
    disposed = false,
    busy = false;
  let generation = 0,
    example = "";
  async function run(job: () => Promise<void>) {
    if (busy || disposed) return;
    busy = true;
    back.disabled = true;
    root.setAttribute("aria-busy", "true");
    try {
      await job();
    } catch (err) {
      if (!disposed)
        status.textContent =
          err instanceof Error ? err.message : "Request failed. Try again.";
    } finally {
      busy = false;
      back.disabled = false;
      root.removeAttribute("aria-busy");
    }
  }
  function setScreen(isList: boolean) {
    list.hidden = !isList;
    viewport.hidden = isList;
    upload.hidden = !isList;
    back.hidden = isList;
    searchBox.hidden = counter.hidden = !isList;
    env.panel.classList.toggle("control-panel-list", isList);
  }
  function showList() {
    generation++;
    status.textContent = "";
    setScreen(true);
    drawList();
  }
  function startDetail() {
    generation++;
    detail.replaceChildren();
    status.textContent = "";
    setScreen(false);
    return generation;
  }
  function drawList() {
    body.replaceChildren();
    const word = search.value.trim().toLowerCase();
    const matches = items.filter(i => [displayName(i), i.key, i.target, i.description].some(v => v?.toLowerCase().includes(word)));
    for (const item of matches) {
      const row = body.insertRow();
      const open = button(displayName(item), () => show(item), "link");
      open.dataset["key"] = item.key;
      row.insertCell().append(open);
      row.insertCell().textContent = item.key;
      row.insertCell().textContent = item.source === "builtin" ? "Built-in" : "Imported";
      row.insertCell().append(stateBadge(item));
      row.onclick = event => { if (!open.contains(event.target as Node)) show(item); };
    }
    counter.textContent = word ? matches.length + " / " + items.length : String(items.length);
    if (!matches.length) {
      const empty = body.insertRow().insertCell();
      empty.colSpan = headers.cells.length;
      empty.textContent = word ? "No matching " + plural.toLowerCase() + "." : "No " + plural.toLowerCase() + " configured.";
    }
  }
  function show(item: Item) {
    const version = startDetail();
    selected = item.key;
    const heading = node("h2", displayName(item));
    heading.tabIndex = -1;
    const title = node("header", undefined, "form-title-heading");
    title.append(heading, stateBadge(item));
    detail.append(title, node("p", item.description));
    const fields = node("dl", undefined, "ai-cap-fields");
    fields.append(node("dt", "Technical name"), node("dd", item.key));
    if (item.target && item.target !== item.key) fields.append(node("dt", "Target"), node("dd", item.target));
    heading.focus();

    for (const [label, entries] of [
      ["Required models", item.read_models],
      ["Required tools", item.tools],
      ["Trigger phrases", item.phrases],
    ] as const) {
      if (entries?.length)
        fields.append(node("dt", label), node("dd", entries.join(", ")));
    }

    const defaults = node("input");
    defaults.type = "checkbox";
    defaults.checked = item.default_enabled;
    const policy = node("select");
    for (const [value, label] of [
      ["inherit", "Use global default"],
      ["enabled", "Enabled"],
      ["disabled", "Disabled"],
    ] as const)
      policy.add(new Option(label, value));
    policy.value = item.override_mode;
    policy.disabled = item.version === 0;
    const global = labelled("Enabled by default for all companies", defaults);
    global.className = "ai-cap-checkbox";
    global.prepend(defaults);
    const accessLabel = {
      write: item.source === "upload" ? "Requires ERP approval" : "ERP action approval policy",
      read: "Read access", guidance: "Assistant guidance", tool: "Built-in assistant tool",
    }[item.effect] ?? item.effect;
    fields.append(node("dt", "Access"), node("dd", accessLabel));
    const info = node("section", undefined, "form-group");
    info.append(node("h3", "Definition", "form-group-title"), fields);
    const availability = node("section", undefined, "form-group");
    availability.append(node("h3", "Availability", "form-group-title"), global, labelled("Override for " + companyName, policy));
    const groups = node("div", undefined, "record-form");
    groups.append(info, availability);
    detail.append(groups);
    const controls = node("div");
    controls.className = "ai-cap-buttons";
    if (item.version > 0)
      controls.append(
        button(
          "Save settings",
          () =>
            void run(async () => {
              await rpc("configure", {
                key: item.key,
                default_enabled: defaults.checked,
                override_mode: policy.value,
              });
              await refresh(item.key);
              status.textContent = "Settings saved.";
            }),
          primary,
        ),
      );
    if (item.draft_version)
      controls.append(
        button(
          "Publish draft v" + item.draft_version,
          () =>
            void run(async () => {
              await rpc("publish", {
                key: item.key,
                version: item.draft_version,
                default_enabled: defaults.checked,
              });
              await refresh(item.key);
              status.textContent = "Version published.";
            }),
        ),
      );
    const history = node("div", undefined, "table-scroll ai-cap-history");
    controls.append(
      button(
        "View history",
        () =>
          void run(async () => {
            const response = await rpc<{ events: AuditEvent[] }>("history", {
              key: item.key,
            });
            if (generation !== version || disposed) return;
            history.replaceChildren();
            if (!response.events.length) {
              history.textContent = "No changes recorded.";
              return;
            }
            const log = node("table", undefined, "list-table list-auto-layout");
            log.setAttribute("aria-label", "Configuration history");
            const header = log.createTHead().insertRow();
            for (const caption of ["When", "Change", "Version", "User", "Global default", "Company override"]) {
              const th = node("th", caption);
              th.scope = "col";
              header.append(th);
            }
            const rows = log.createTBody();
            for (const event of response.events) {
              const row = rows.insertRow();
              for (const value of [event.at, event.action, String(event.version), String(event.actor_id),
                event.default_enabled ? "Enabled" : "Disabled", event.company_id === null ? "—" : event.override_mode]) {
                row.insertCell().textContent = value;
              }
            }
            history.append(log);
          }),
      ),
    );
    detail.append(controls, history);
  }
  function importer() {
    const version = startDetail();

    const file = node("input");
    file.type = "file";
    file.accept = kind === "tool" ? ".json" : ".md";
    const content = node("textarea");
    content.rows = 9;
    content.spellcheck = false;
    let validated: string | undefined;
    const summary = node("p"),
      save = button(
        "Save draft",
        () =>
          void run(async () => {
            if (validated !== content.value) return;
            const saved = await rpc<Definition>("save_draft", {
              content: validated,
            });
            await refresh(saved.key);
            status.textContent = "Draft saved.";
          }),
        primary,
      );
    const invalidate = () => {
      validated = undefined;
      save.disabled = true;
      summary.textContent = "";
    };
    invalidate();
    content.oninput = invalidate;
    file.onchange = () =>
      void run(async () => {
        invalidate();
        const chosen = file.files?.[0];
        if (!chosen) return;
        if (chosen.size > 16 * 1024)
          throw new Error("Choose a file of 16 KiB or less.");
        const text = await chosen.text();
        if (generation === version) {
          content.value = text;
          content.dispatchEvent(new Event("input"));
        }
      });
    const preview = button(
      "Preview",
      () =>
        void run(async () => {
          invalidate();
          const draft = content.value;
          const out = await rpc<Definition>("preview_import", {
            content: draft,
          });
          if (generation !== version || content.value !== draft) return;
          summary.textContent = [
            out.name,
            out.description,
            out.target,
            out.effect,
            "v" + out.version,
          ]
            .filter(Boolean)
            .join(" · ");
          validated = draft;
          save.disabled = false;
        }),
    );
    const buttons = node("div");
    buttons.className = "ai-cap-buttons";
    buttons.append(preview, save);
    if (example) {
      const sample = button("Load example", () => {
        invalidate();
        content.value = example;
        content.focus();
      });
      const toggle = () => {
        sample.disabled = content.value.trim().length > 0;
      };
      content.addEventListener("input", toggle);
      sample.addEventListener("click", toggle);
      buttons.append(sample);
    }
    detail.append(
      node("h2", kind === "tool" ? "Import a tool" : "Import a skill"),
      labelled(kind === "tool" ? "Tool JSON" : "SKILL.md", file),
      node("small", "Maximum file size: 16 KiB."),
      labelled("Definition", content),
      buttons,
      summary,
    );
    file.focus();
  }
  async function refresh(key?: string) {
    const data = await rpc<{
      items: Item[];
      company_id: number;
      example?: string;
    }>("catalog");
    if (disposed) return;
    if (data.company_id !== company || !Array.isArray(data.items))
      throw new Error("The company changed. Reopen these settings.");
    example = data.example ?? "";
    items = data.items;
    const item = items.find(x => x.key === key);
    if (item) show(item);
    else showList();
  }
  search.oninput = drawList;
  root.append(status, list, viewport);
  await refresh();
  env.panel.classList.add("ai-cap-panel");
  searchSlot.append(searchBox);
  toolsSlot.append(counter);
  env.controls.append(upload, back);
  env.host.append(root);
  return {
    dispose() {
      disposed = true;
      generation++;
      upload.remove(); back.remove(); searchBox.remove(); counter.remove();
      env.panel.classList.remove("control-panel-list", "ai-cap-panel");
      root.remove();
    },
  };
}
