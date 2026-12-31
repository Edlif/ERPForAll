/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, test, vi } from "vitest";
import { decodeAst, parseBoundedJson } from "../../../../web/packages/expr/src/index.js";
import { buttonHidden, runObjectButton, type ButtonEnvironment } from "../src/client/buttons.js";
import type { ButtonNode, Field } from "../src/client/metadata.js";

const xml = readFileSync(resolve(process.cwd(), "..", "addons/quality_control/views/quality_control_views.xml"), "utf8");
const form = new DOMParser().parseFromString(xml, "application/xml").querySelector('record[id="view_quality_check_form"] form')!;
const fields: Field[] = ["release_cycle", "can_review_release"].map(name => ({
  name, kind: name === "release_cycle" ? "char" : "boolean", label: name, required: false, readonly: true,
  selection: null, relation: null, relationField: null,
}));

function action(name: string): ButtonNode {
  const el = form.querySelector(`header button[name="${name}"]`)!;
  expect(el.getAttribute("groups")).toBe("stock.group_stock_manager");
  const label = el.getAttribute("string")!;
  expect(label).toBeTruthy();
  return { kind: "button", name, label, variant: "secondary", confirm: el.getAttribute("confirm"), invisible: null };
}

function owner() {
  const call = vi.fn<ButtonEnvironment["call"]>(async () => null);
  const env: ButtonEnvironment = {
    model: "quality.check", id: () => 17, context: { allowed_company_ids: [3] }, fields,
    values: () => ({ release_cycle: "42" }), dirty: () => false, save: vi.fn(async () => {}),
    confirm: vi.fn(async () => true), call, reload: vi.fn(async () => {}),
  };
  return env;
}

test("requesting release waits for the disposition to save and reloads the inspection", async () => {
  const env = owner();
  let dirty = true;
  env.dirty = () => dirty;
  env.save = async () => false;
  await runObjectButton(action("action_release_hold"), env);
  expect(env.call).not.toHaveBeenCalled();
  env.save = async () => { dirty = false; };
  await runObjectButton(action("action_release_hold"), env);
  expect(env.call).toHaveBeenCalledExactlyOnceWith("quality.check", "action_release_hold", { ids: [17], context: env.context });
  expect(env.reload).toHaveBeenCalledOnce();
});

const ast = (nodes: unknown[]) => decodeAst(parseBoundedJson(JSON.stringify({ schema: 1, nodes })));

test("only eligible reviewers see approval and the decision carries the displayed review cycle", async () => {
  const env = owner();
  const button = action("action_approve_release");
  const el = form.querySelector('button[name="action_approve_release"]')!;
  expect(el.getAttribute("invisible")).toBe("not can_review_release");
  button.invisible = ast([{ kind: "name", name: "can_review_release" }, { kind: "unary", op: "not", operand: 0 }]);
  expect(buttonHidden(button, fields, { can_review_release: false })).toBe(true);
  expect(buttonHidden(button, fields, { can_review_release: true })).toBe(false);
  for (const name of ["action_approve_release", "action_withdraw_release"]) {
    const node = action(name);
    expect(form.querySelector(`button[name="${name}"]`)!.getAttribute("context")).toBe("{'release_cycle': release_cycle}");
    node.details = {
      size: "normal", circle: false, classes: [], debounce_ms: 0, block_ui: false,
      context: ast([
        { kind: "literal", value: { kind: "str", value: "release_cycle" } },
        { kind: "name", name: "release_cycle" }, { kind: "dict", items: [[0, 1]] },
      ]),
    };
    env.confirm = async () => false;
    await runObjectButton(node, env);
    expect(env.call).not.toHaveBeenCalledWith("quality.check", name, expect.anything());
    env.confirm = async () => true;
    await runObjectButton(node, env);
    expect(env.call).toHaveBeenCalledWith("quality.check", name, { ids: [17], context: { ...env.context, release_cycle: "42" } });
  }
});
