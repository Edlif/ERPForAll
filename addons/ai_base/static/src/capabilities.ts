/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import type {
  ClientActionEnvironment,
  ClientActionHandle,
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
function node<K extends keyof HTMLElementTagNameMap>(tag: K, text?: string) {
  const n = document.createElement(tag);
  if (text !== undefined) n.textContent = text;
  return n;
}
function button(label: string, action: () => void, primary = false) {
  const n = node("button", label);
  n.type = "button";
  n.className =
    "erp-button " + (primary ? "erp-button-primary" : "erp-button-secondary");
  n.onclick = action;
  return n;
}
function labelled(caption: string, input: HTMLElement) {
  const label = node("label", caption);
  label.append(input);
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
  const root = node("section"),
    toolbar = node("header"),
    list = node("ul"),
    detail = node("section");
  const status = node("p"),
    search = node("input"),
    grid = node("div");
  root.className = "ai-cap-settings";
  grid.className = "ai-cap-grid";
  detail.className = "ai-cap-detail";
  status.setAttribute("role", "status");
  search.type = "search";
  search.placeholder = kind === "tool" ? "Search tools" : "Search skills";
  search.setAttribute("aria-label", search.placeholder);
  list.setAttribute("aria-label", kind === "tool" ? "Tools" : "Skills");
  const title = node("strong", companyName);
  let items: Item[] = [],
    selected = "",
    disposed = false,
    busy = false;
  let generation = 0,
    example = "";
  async function run(job: () => Promise<void>) {
    if (busy || disposed) return;
    busy = true;
    root.setAttribute("aria-busy", "true");
    try {
      await job();
    } catch (err) {
      if (!disposed)
        status.textContent =
          err instanceof Error ? err.message : "Request failed. Try again.";
    } finally {
      busy = false;
      root.removeAttribute("aria-busy");
    }
  }
  function startDetail() {
    generation++;
    detail.replaceChildren();
    status.textContent = "";
    return generation;
  }
  function drawList() {
    list.replaceChildren();
    const word = search.value.trim().toLowerCase();
    for (const item of items.filter((i) =>
      [i.name, i.key, i.target, i.description].some((v) =>
        v?.toLowerCase().includes(word),
      ),
    )) {
      const row = node("li"),
        open = button(item.name, () => show(item));
      open.className = "ai-cap-row";
      open.append(
        node("small", item.source === "builtin" ? "Built-in" : "Imported"),
      );
      open.append(
        node(
          "span",
          item.version === 0 ? "Draft" : item.enabled ? "Enabled" : "Disabled",
        ),
      );
      if (item.key === selected) open.setAttribute("aria-current", "true");
      row.append(open);
      list.append(row);
    }
    if (!list.children.length) list.append(node("li", "No matching entries."));
  }
  function show(item: Item) {
    const version = startDetail();
    selected = item.key;
    drawList();
    detail.append(
      node("h2", item.name),
      node("p", item.description),
      node("code", item.target || item.key),
    );
    const references = node("dl");
    for (const [label, entries] of [
      ["Required models", item.read_models],
      ["Required tools", item.tools],
      ["Trigger phrases", item.phrases],
    ] as const) {
      if (entries?.length)
        references.append(node("dt", label), node("dd", entries.join(", ")));
    }
    if (references.childElementCount) detail.append(references);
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
    detail.append(
      node(
        "p",
        {
          write:
            item.source === "upload"
              ? "Requires ERP approval"
              : "Uses the ERP action’s approval policy",
          read: "Read access",
          guidance: "Assistant guidance",
          tool: "Built-in assistant tool",
        }[item.effect] ?? item.effect,
      ),
      global,
      labelled("Override for " + companyName, policy),
    );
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
          true,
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
    const history = node("ol");
    controls.append(
      button(
        "View history",
        () =>
          void run(async () => {
            const response = await rpc<{ events: AuditEvent[] }>("history", {
              key: item.key,
            });
            if (generation !== version || disposed) return;
            history.replaceChildren(
              ...response.events.map((e) =>
                node(
                  "li",
                  [
                    e.at,
                    e.action,
                    "v" + e.version,
                    "User " + e.actor_id,
                    "Global " + (e.default_enabled ? "enabled" : "disabled"),
                    companyName + " · " + e.override_mode,
                  ].join(" · "),
                ),
              ),
            );
            if (!history.children.length)
              history.append(node("li", "No changes recorded."));
          }),
      ),
    );
    detail.append(controls, history);
  }
  function importer() {
    const version = startDetail();
    selected = "";
    drawList();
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
        true,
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
    const item = items.find((x) => x.key === key) ?? items[0];
    if (item) show(item);
    else importer();
  }
  toolbar.append(
    title,
    search,
    button(kind === "tool" ? "Import tool" : "Import skill", importer, true),
  );
  search.oninput = drawList;
  grid.append(list, detail);
  root.append(toolbar, status, grid);
  await refresh();
  env.host.append(root);
  return {
    dispose() {
      disposed = true;
      generation++;
      root.remove();
    },
  };
}
