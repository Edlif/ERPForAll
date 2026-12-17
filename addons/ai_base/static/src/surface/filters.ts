/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { fieldLabel } from "../surface-i18n.js";
import { icon, t } from "@erpforall/client";
import { display, object } from "../surface-data.js";
import type { Layout, SurfaceNode } from "./catalog.js";
import { element } from "./panels.js";

type Selection = {choice?: string; from?: string; through?: string};

/** Keep the original options when a narrowed result comes back, including relation IDs. */
export class SurfaceFilter {
  value: Selection = {};
  private readonly choices = new Map<string, {value: unknown; label: string}>();

  constructor(readonly node: SurfaceNode<"Filter">, layout: Layout) {
    if (node.kind !== "choice") return;
    const data = layout.data();
    for (const index of node.panels) {
      const records = data[index]!["records"] as unknown[];
      for (const row of records) {
        const cell = object(row)[node.field];
        const value = Array.isArray(cell) ? cell[0] : cell;
        if (value !== null && !["string", "boolean", "number"].includes(typeof value)) {
          throw new Error(t("Invalid filter value."));
        }
        this.choices.set(JSON.stringify(value), {value: value ?? false, label: display(cell)});
      }
    }
  }

  /** A revised report can keep a selection only if it still addresses the same field and models. */
  restore(old: SurfaceFilter, prior: Layout, current: Layout) {
    const {field, kind, panels} = this.node;
    if (old.node.field !== field || old.node.kind !== kind) return false;
    const models = new Set(old.node.panels.map(i => prior.surface.panels[i]!.model));
    if (!panels.every(i => models.has(current.surface.panels[i]!.model))) return false;
    const {choice, from, through} = old.value;
    if (choice && !this.choices.has(choice)) return false;
    this.value = {...old.value};
    return !!(choice || from || through);
  }

  constraints(): unknown[] {
    const {choice, from, through} = this.value;
    const {field} = this.node;
    if (choice) {
      const option = this.choices.get(choice);
      if (!option) throw new Error(t("Choose one of the available values."));
      return [[field, "=", option.value]];
    }
    if (from && through && through < from) throw new Error(t("The end date is before the start date."));
    const range: unknown[] = [];
    if (from) range.push([field, ">=", from]);
    if (through) {
      const next = new Date(through + "T00:00:00Z");
      next.setUTCDate(next.getUTCDate() + 1);
      if (next.getUTCFullYear() > 9999) throw new Error(t("Choose an earlier end date."));
      range.push([field, "<", next.toISOString().slice(0, 10)]);
    }
    return range;
  }

  control(onChange: () => void, sync: Set<() => void>, enabled: boolean) {
    const field = element("fieldset"); field.className = "ai-surface-filter";
    field.disabled = !enabled;
    const label = fieldLabel(this.node.label);
    const legend = element("legend", label);
    legend.prepend(icon(this.node.kind === "choice" ? "sliders-horizontal" : "calendar-days"));
    field.append(legend);
    const bind = (input: HTMLInputElement | HTMLSelectElement, key: keyof Selection, name: string) => {
      input.setAttribute("aria-label", name);
      input.onchange = () => { this.value[key] = input.value; onChange(); };
      sync.add(() => { input.value = this.value[key] ?? ""; });
      field.append(input);
    };
    if (this.node.kind === "choice") {
      const select = element("select");
      const all = element("option", t("All")); all.value = ""; select.append(all);
      for (const [value, entry] of this.choices) {
        const option = element("option", entry.label); option.value = value; select.append(option);
      }
      bind(select, "choice", label);
    } else {
      const from = element("input"), through = element("input");
      from.type = through.type = "date";
      bind(from, "from", t("{label} from", {label}));
      field.append(element("span", t("to")));
      bind(through, "through", t("{label} through", {label}));
    }
    return field;
  }
}

/** Always rebuild from the initial query, preserving its domain when filters change or reset. */
export function filteredDefinition(layout: Layout, filters: Map<string, SurfaceFilter>): string {
  const panels = layout.surface.panels.map(spec => ({...spec, domain: [...spec.domain]}));
  for (const filter of filters.values()) {
    const extra = filter.constraints();
    for (const index of filter.node.panels) panels[index]!.domain.push(...extra);
  }
  return JSON.stringify({surface: {...layout.surface, panels}});
}
