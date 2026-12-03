/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { el } from "./dom.js";
import { icon, menuIcon } from "./icons.js";
import type { MenuDestination } from "./menu-search.js";

interface SearchOptions {
  find(query: string): readonly MenuDestination[];
  href(entry: MenuDestination): string;
  choose(entry: MenuDestination): void;
}
let nextSearch = 0;

/** Shared inline and popover combobox. Native links retain middle-click and modified-click behavior. */
export function menuSearchResults(input: HTMLInputElement, options: SearchOptions, inline = false) {
  const results = el("div", undefined, inline ? "home-menu-results" : "office-menu-results");
  results.id = `menu-search-results-${++nextSearch}`; results.setAttribute("role", "listbox"); results.hidden = true;
  input.type = "search"; input.maxLength = 160; input.placeholder = "Search apps and menus…";
  input.setAttribute("aria-label", "Search apps and menus"); input.setAttribute("role", "combobox");
  input.setAttribute("aria-autocomplete", "list"); input.setAttribute("aria-expanded", "false");
  input.setAttribute("aria-controls", results.id);
  let shown: readonly MenuDestination[] = [], active = -1;
  const close = (): void => {
    results.hidden = true; input.setAttribute("aria-expanded", "false"); input.removeAttribute("aria-activedescendant"); active = -1;
  };
  const select = (entry: MenuDestination): void => {
    if (!inline) { input.value = ""; input.focus(); close(); }
    options.choose(entry);
  };
  function highlight(index: number, scroll: boolean): void {
    results.children[active]?.setAttribute("aria-selected", "false");
    active = index;
    const option = results.children[active];
    if (option instanceof HTMLElement) {
      input.setAttribute("aria-activedescendant", option.id); option.setAttribute("aria-selected", "true");
      if (scroll) option.scrollIntoView?.({ block: "nearest" });
    } else input.removeAttribute("aria-activedescendant");
  }
  const render = (): number => {
    if (input.disabled || inline && !input.value.trim()) { close(); return 0; }
    shown = options.find(input.value);
    active = -1;
    const fragment = document.createDocumentFragment();
    for (const [index, entry] of shown.entries()) {
      const option = el("a", entry.path, inline ? "home-menu-result" : "office-menu-option");
      option.href = options.href(entry);
      option.id = `${results.id}-${index}`; option.tabIndex = -1; option.dataset["menuId"] = String(entry.id);
      option.setAttribute("role", "option"); option.setAttribute("aria-selected", "false");
      if (!inline || entry.id === entry.root) option.prepend(menuIcon(entry.icon));
      option.addEventListener("click", event => {
        if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
        event.preventDefault(); select(entry);
      });
      fragment.append(option);
    }
    if (!shown.length) fragment.append(el("p", "No matching apps or menus.", inline ? "home-menu-empty" : "office-menu-empty"));
    results.replaceChildren(fragment); results.hidden = false; input.setAttribute("aria-expanded", "true");
    highlight(inline && shown.length ? 0 : -1, false);
    results.scrollTop = 0;
    return shown.length;
  };
  input.addEventListener("keydown", event => {
    if (input.disabled || event.isComposing) return;
    if (event.key === "Escape" && !inline) { event.preventDefault(); event.stopPropagation(); close(); return; }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (inline && results.hidden) return;
      event.preventDefault(); if (results.hidden) render();
      if (shown.length) {
        const next = active < 0 ? (event.key === "ArrowDown" ? 0 : shown.length - 1)
          : (active + (event.key === "ArrowDown" ? 1 : -1) + shown.length) % shown.length;
        highlight(next, true);
      }
    } else if (event.key === "Enter" && !results.hidden) {
      const entry = shown[active] ?? (shown.length === 1 ? shown[0] : undefined);
      if (entry) {
        event.preventDefault();
        if (event.metaKey || event.ctrlKey) window.open(options.href(entry), "_blank", "noopener,noreferrer");
        else select(entry);
      }
    } else if (event.key === "Tab" && !inline) close();
  });
  return { results, render, close };
}

export function headerMenuSearch(options: SearchOptions): { node: HTMLElement; ready(): void; dispose(): void } {
  const node = el("div", undefined, "office-header-search"), input = el("input");
  const { results, render, close } = menuSearchResults(input, options);
  input.disabled = true; node.append(icon("search"), input, results);
  input.addEventListener("input", render); input.addEventListener("focus", render);
  input.addEventListener("blur", event => { if (!(event.relatedTarget instanceof Node) || !node.contains(event.relatedTarget)) close(); });
  const outside = (event: Event): void => { if (event.target instanceof Node && !node.contains(event.target)) close(); };
  document.addEventListener("pointerdown", outside);
  let disposed = false;
  return { node, ready(): void { if (!disposed) input.disabled = false; }, dispose(): void {
    disposed = true; input.disabled = true; document.removeEventListener("pointerdown", outside); close(); results.replaceChildren();
  } };
}
