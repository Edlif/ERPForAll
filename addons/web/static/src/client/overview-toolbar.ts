/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { button } from "./dom.js";
import { overviewToolbarActions, type ShellNavigation } from "./registry.js";

export function overviewToolbarButtons(model: string, viewType: string, domain: () => unknown[],
  openAction: ShellNavigation["openAction"], run: (task: () => Promise<void>) => void): HTMLButtonElement[] {
  return overviewToolbarActions.entries()
    .filter(([, action]) => action.model === model && action.viewType === viewType)
    .map(([, action]) => button(action.label, () => run(() => openAction(action.request(domain())))));
}
