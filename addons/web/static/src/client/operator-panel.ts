/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { el } from "./dom.js";
import { icon, type IconName } from "./icons.js";

export function operatorPanel(title: string, symbol: IconName) {
  const workspace = el("div", undefined, "operator-workspace");
  const panel = el("section", undefined, "operator-panel");
  const header = el("header", undefined, "operator-panel-heading");
  const heading = el("h2", title);
  heading.prepend(icon(symbol));
  header.append(heading);
  panel.append(header);
  workspace.append(panel);
  return { workspace, panel, header, heading };
}

export function operatorFacts(rows: ReadonlyArray<readonly [string, string]>) {
  const facts = el("dl", undefined, "operator-facts");
  for (const [label, value] of rows) {
    const field = el("div");
    field.append(el("dt", label), el("dd", value));
    facts.append(field);
  }
  return facts;
}
