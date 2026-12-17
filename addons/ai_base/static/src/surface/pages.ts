/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import "../surface-i18n.js";
import { icon, t } from "@erpforall/client";
import type { SurfaceNode } from "./catalog.js";
import { button, element } from "./panels.js";

let nextGroup = 0;

/** Keep each child mounted so navigation preserves draft fields, sorting and focus. */
export function pages(node: SurfaceNode<"Stepper" | "Tabs">, contents: HTMLElement[],
  selected: Map<string, string>, sync: Set<() => void>, notify: () => void) {
  const root = element("div"), nav = element("div");
  const prefix = "ai-surface-pages-" + ++nextGroup;
  const active = () => Math.max(0, node.children.indexOf(selected.get(node.id) ?? ""));
  const select = (index: number) => {
    selected.set(node.id, node.children[index]!);
    notify();
  };
  const panels = contents.map((child, index) => {
    const panel = element("div");
    panel.id = prefix + "-page-" + index; panel.append(child);
    panel.tabIndex = 0;
    return panel;
  });
  root.append(nav, ...panels);
  sync.add(() => panels.forEach((panel, i) => { panel.hidden = i !== active(); }));
  if (node.component === "Stepper") {
    nav.className = "ai-surface-progress";
    const previous = button(t("Previous"), () => select(active() - 1));
    const next = button(t("Next"), () => select(active() + 1));
    const text = element("strong"); text.setAttribute("aria-live", "polite");
    nav.append(previous, text, next);
    sync.add(() => {
      const index = active();
      nav.style.setProperty("--step-progress", 100 * (index + 1) / panels.length + "%");
      previous.disabled = index === 0; next.disabled = index === panels.length - 1;
      text.textContent = t("Step {step} of {total}", {step:index + 1, total:panels.length}) + " · " + node.labels[index];
    });
    return root;
  }
  nav.className = "ai-surface-tablist";
  nav.setAttribute("role", "tablist");
  nav.setAttribute("aria-label", t("Report views"));
  const tabs = panels.map((panel, index) => {
    const tab = button(node.labels[index]!, () => select(index));
    const content = contents[index]!;
    if (content.classList.contains("ai-surface-chart")) tab.prepend(icon("chart-column"));
    if (content.classList.contains("ai-surface-table")) tab.prepend(icon("list"));
    tab.id = prefix + "-tab-" + index;
    tab.setAttribute("role", "tab"); tab.setAttribute("aria-controls", panel.id);
    panel.setAttribute("role", "tabpanel"); panel.setAttribute("aria-labelledby", tab.id);
    nav.append(tab);
    return tab;
  });
  sync.add(() => tabs.forEach((tab, i) => {
    tab.tabIndex = i === active() ? 0 : -1;
    tab.setAttribute("aria-selected", String(tab.tabIndex === 0));
  }));
  nav.onkeydown = event => {
    const count = tabs.length;
    const index = event.key === "ArrowRight" ? (active() + 1) % count
      : event.key === "ArrowLeft" ? (active() - 1 + count) % count
      : event.key === "Home" ? 0 : event.key === "End" ? count - 1 : -1;
    if (index < 0) return;
    event.preventDefault(); select(index); tabs[index]!.focus();
  };
  return root;
}
