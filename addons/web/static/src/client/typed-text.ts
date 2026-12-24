// SPDX-License-Identifier: MIT OR Apache-2.0
// Text a user typed and has not committed yet, put back into the control a redraw created.

type TextControl = HTMLInputElement | HTMLTextAreaElement;

/** Controls that show restored text no `change` event has committed yet. */
const uncommitted = new WeakSet<Element>();
const watched = new WeakSet<Element>();

/** Puts typed text back after a redraw. A browser sends no `change` on leaving a control whose value was set by code,
 *  so the text would show in the form and never reach the record: leaving the control commits it here. */
export function restoreTyped(control: TextControl, value: string): void {
  control.value = value;
  control.dispatchEvent(new Event("input"));
  uncommitted.add(control);
  if (watched.has(control)) return;
  watched.add(control);
  control.addEventListener("change", () => { uncommitted.delete(control); });
  control.addEventListener("blur", () => {
    if (!uncommitted.delete(control) || !control.closest(".field-dirty,.field-invalid")) return;
    control.dispatchEvent(new Event("change", { bubbles: true }));
  });
}

/** Call before controls are taken out of the page: a browser may send `blur` to a removed focused control, and that
 *  must not commit text the user dropped or the next redraw restores. */
export function forgetTyped(controls: Iterable<Element>): void {
  for (const control of controls) uncommitted.delete(control);
}
