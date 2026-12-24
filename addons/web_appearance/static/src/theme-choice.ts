/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// The Appearance field of My Preferences: a text field shown as the ordinary selection over the installed themes, with
// the empty value named after what it does (follow the company).
import { ClientError, el, resolveFieldWidget } from "@erpforall/client";
import type { WidgetEnvironment, WidgetHandle } from "@erpforall/client";

type Choices = readonly (readonly [string, string])[];

/** The value the selection shows for "no own theme"; the field itself stores nothing. */
export const COMPANY = "company";

/** The installed themes of an `erp_list_themes` answer, by name. */
export function installedThemes(raw: unknown): Choices {
  const themes = typeof raw === "object" && raw !== null ? (raw as Record<string, unknown>)["themes"] : undefined;
  if (!Array.isArray(themes)) throw new ClientError("server", "Invalid theme list.");
  return themes.flatMap(entry => {
    const theme = typeof entry === "object" && entry !== null ? entry as Record<string, unknown> : {};
    const id = theme["id"], name = theme["name"], state = theme["state"];
    if (typeof id !== "string" || typeof name !== "string" || typeof state !== "string") throw new ClientError("server", "Invalid theme list.");
    return state === "available" ? [] : [[id, name] as const];
  });
}

export function themeChoiceWidget(environment: WidgetEnvironment): WidgetHandle {
  const selection = resolveFieldWidget("selection", "form");
  const current = typeof environment.value === "string" && environment.value !== "" ? environment.value : COMPANY;
  const build = (themes: Choices, locked: boolean): WidgetHandle => {
    const offered: Choices = [[COMPANY, "Company theme"], ...themes];
    // A stored theme that is no longer installed stays visible instead of failing the form.
    const choices = offered.some(([id]) => id === current) ? offered : [...offered, [current, `${current} (not installed)`] as const];
    const change = (value: unknown): void => environment.change(value === COMPANY || value === false || value === null ? false : value);
    const handle = selection.render({
      ...environment, value: current, change,
      field: { ...environment.field, kind: "selection", widget: "selection", selection: choices, readonly: environment.field.readonly || locked },
    });
    // No own theme is the entry "Company theme"; a second, unnamed empty entry would only repeat it.
    handle.node.querySelector('option[value=""]')?.remove();
    return handle;
  };
  const holder = el("div", undefined, "preference-choice");
  let inner = build([], true), disposed = false;
  holder.append(inner.node);
  void environment.rpc.call("ir.config.setting", "erp_list_themes", { context: environment.context }).then(raw => {
    if (disposed) return;
    const next = build(installedThemes(raw), false);
    inner.dispose();
    inner = next;
    holder.replaceChildren(next.node);
  }).catch((error: unknown) => { if (!disposed) environment.report(error); });
  return { node: holder, dispose: () => { disposed = true; inner.dispose(); } };
}
