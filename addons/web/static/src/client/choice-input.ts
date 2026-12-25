/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
/** A searchable choice over a text value: the user sees and searches names, the owner keeps the stored text. It looks
 *  and works like the many2one input. Choices may lead to more choices (a contact's city), and an owner that takes any
 *  text (`free`) gets what was typed. */
import { createAutocomplete, type AutocompleteHandle, type AutocompleteOption } from "./autocomplete.js";
import { button, el } from "./dom.js";
import type { EditorEnvironment } from "./editor-types.js";
import { icon } from "./icons.js";
import { registerTranslations, t } from "./translate.js";

registerTranslations("id", {
  "Clear {label}": "Kosongkan {label}",
  "Search {label}…": "Cari {label}…",
  "{count} more, type to narrow the list": "{count} lagi, ketik untuk mempersempit daftar",
});

/** Most choices listed at once; the rest is found by typing. */
const SHOWN = 80;

export interface Choice {
  value: string;
  label: string;
  /** Shown after the name in the list and searched too, e.g. the technical name. */
  detail?: string;
  /** More choices behind this one, listed when it is opened. */
  into?: () => Promise<readonly Choice[]>;
  /** The entry only opens `into`; it is not a value itself. */
  only?: boolean;
}
export interface ChoiceInputOptions {
  label: string;
  value: string;
  environment: EditorEnvironment;
  /** The choices; called again each time the list opens, so owners cache what is slow. */
  choices(query: string): Promise<readonly Choice[]>;
  /** The name of a stored value, or null when it is unknown. Absent: looked up among the choices. */
  nameOf?(value: string): Promise<string | null>;
  change(value: string): void;
  /** What an empty value means, shown in the empty input. */
  placeholder?: string;
  required?: boolean;
  disabled?: boolean;
  /** Any text is a value; the choices are suggestions. */
  free?: boolean;
}
export interface ChoiceInput {
  readonly node: HTMLElement;
  readonly input: HTMLInputElement;
  /** Show another stored value without telling the owner. */
  show(value: string): void;
  close(): void;
  dispose(): void;
}

const matches = (choice: Choice, words: readonly string[]): boolean => {
  const text = `${choice.label} ${choice.detail ?? ""} ${choice.value}`.toLowerCase();
  return words.every(word => text.includes(word));
};
/** Choices that hold every typed word, those whose name starts with the typed text first. */
export function filterChoices(choices: readonly Choice[], query: string): readonly Choice[] {
  const text = query.trim().toLowerCase();
  if (!text) return choices;
  const found = choices.filter(choice => matches(choice, text.split(/\s+/)));
  const rank = (choice: Choice): number => choice.label.toLowerCase().startsWith(text) || choice.value.toLowerCase() === text ? 0 : 1;
  return found.map((choice, index) => ({ choice, index })).sort((a, b) => rank(a.choice) - rank(b.choice) || a.index - b.index).map(entry => entry.choice);
}

export function createChoiceInput(options: ChoiceInputOptions): ChoiceInput {
  const { environment, label } = options;
  let value = options.value, told = value, shown = options.free ? value : "", lookup = 0, disposed = false;
  let path: { label: string; choices: () => Promise<readonly Choice[]> } | null = null;
  const node = el("div", undefined, "many2one-control choice-input");
  const input = el("input", undefined, "many2one-input");
  input.type = "text"; input.autocomplete = "off"; input.spellcheck = false;
  input.setAttribute("aria-label", label);
  input.placeholder = options.placeholder ?? t("Search {label}…", { label: label.toLowerCase() });
  input.disabled = options.disabled === true;
  const buttons = el("div", undefined, "many2one-buttons");
  const clear = button("", () => { complete.close(); path = null; set(""); tell(); input.focus(); }, "many2one-clear-btn");
  clear.append(icon("x")); clear.setAttribute("aria-label", t("Clear {label}", { label: label.toLowerCase() }));
  if (!options.required && !input.disabled) buttons.append(clear);
  node.append(input, buttons);

  const paint = (name: string, known = true): void => {
    shown = name; input.value = name; input.title = value && name !== value ? value : "";
    node.classList.toggle("choice-input-unknown", !known);
    clear.style.display = value ? "inline-flex" : "none";
  };
  const set = (next: string): void => {
    value = next;
    const turn = ++lookup;
    // The stored text is shown until its name is known, and stays when nothing names it.
    paint(value);
    if (!value || options.free) return;
    const named = options.nameOf ? options.nameOf(value) : options.choices("").then(choices => choices.find(choice => choice.value === value)?.label ?? null);
    named.then(name => {
      if (disposed || turn !== lookup) return;
      // A search the user has begun meanwhile keeps its text; closing it shows the name.
      if (input.value === shown) paint(name ?? value, name !== null); else shown = name ?? value;
    }, error => { if (!disposed && turn === lookup) { node.classList.add("choice-input-unknown"); environment.report(error); } });
  };
  const pick = (choice: Choice): void => {
    path = null; value = choice.value; lookup++;
    paint(options.free ? choice.value : choice.label);
    tell();
  };
  /** Tell the owner once per value: a pick is followed by the browser's own change event. */
  const tell = (): void => { const next = options.free ? value.trim() : value; if (next === told) return; told = next; options.change(next); };
  const open = (choice: Choice): void => {
    path = { label: choice.label, choices: choice.into! };
    input.value = "";
    void complete.search("").catch(environment.report);
  };
  const entries = async (query: string): Promise<AutocompleteOption[]> => {
    const within = path;
    const all = within ? await within.choices() : await options.choices(query);
    const found = filterChoices(all, options.free && query === value ? "" : query);
    const listed: AutocompleteOption[] = found.slice(0, SHOWN).flatMap((choice): AutocompleteOption[] => {
      const name = choice.detail ? `${choice.label}  ·  ${choice.detail}` : choice.label;
      return [
        ...(choice.only ? [] : [{ kind: "option" as const, label: name, select: () => pick(choice) }]),
        ...(choice.into ? [{ kind: "option" as const, label: `${choice.label}  ›`, select: () => open(choice) }] : []),
      ];
    });
    if (within) listed.unshift({ kind: "heading", label: within.label });
    if (found.length > SHOWN) listed.push({ kind: "status", label: t("{count} more, type to narrow the list", { count: found.length - SHOWN }) });
    return listed;
  };
  const complete: AutocompleteHandle = createAutocomplete({
    input, owner: node, environment, alignTo: node, debounceMs: 60, autoSelect: options.free !== true, focusFirst: options.free !== true,
    sources: [{ options: entries }], representedValue: () => shown, onCancel: () => { path = null; },
  });
  if (options.free) {
    input.addEventListener("input", () => { value = input.value; clear.style.display = value ? "inline-flex" : "none"; });
    input.addEventListener("change", () => { shown = value; tell(); });
  }
  input.addEventListener("focus", () => input.select());
  input.addEventListener("click", () => { if (!input.disabled) complete.toggle(input.value === shown ? "" : input.value.trim()); });
  set(value);
  return { node, input, show: next => { path = null; told = next; set(next); }, close: () => complete.close(false), dispose: () => { disposed = true; complete.dispose(); } };
}
