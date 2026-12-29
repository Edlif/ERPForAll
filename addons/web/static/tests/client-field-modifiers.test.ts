/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { expect, test } from "vitest";
import { combineFields, type Field } from "../src/client/metadata.js";
import { effectiveField } from "../src/client/field-modifiers.js";
import { decodeAst, parseBoundedJson } from "../../../../web/packages/expr/src/index.js";
const field: Field = { name: "name", kind: "char", label: "Name", readonly: false, required: false, relation: null, relationField: null, selection: null };
const boolean = (value: boolean) => decodeAst(parseBoundedJson(JSON.stringify({ schema: 1, nodes: [{ kind: "literal", value: { kind: "bool", value } }] })));
/// (partial: effective modifier evaluation and repeated occurrence combinations)
test("effective field occurrences retain AND readonly/invisible and OR required/force-save", () => {
  const first = effectiveField({ ...field, modifiers: { readonly: boolean(true), required: boolean(true), invisible: boolean(true) }, forceSave: true }, [field], {});
  const second = effectiveField({ ...field, modifiers: { readonly: boolean(false), required: boolean(false), invisible: boolean(false) } }, [field], {});
  expect(combineFields([first, second])[0]).toMatchObject({ readonly: false, required: true, invisible: false, forceSave: true });
});
/// (partial: modifier name failure is an explicit blocking validation error)
test("modifier evaluation failure never substitutes a boolean", () => {
  const expr = decodeAst(parseBoundedJson(JSON.stringify({ schema: 1, nodes: [{ kind: "name", name: "missing" }] })));
  expect(() => effectiveField({ ...field, modifiers: { readonly: expr, required: null, invisible: null } }, [field], {})).toThrowError(expect.objectContaining({ kind: "validation", message: "Cannot evaluate readonly for Name: NameError: name 'missing' is not defined" }));
});

test("a field modifier reads only its expression operands", () => {
  const models: Field = {...field, name: "allowed_models", kind: "text"};
  const values = {allowed_models: ["local-model"]};
  const visible = effectiveField({...field, modifiers: {readonly: null, required: null, invisible: boolean(false)}}, [field, models], values);
  expect(visible.invisible).toBe(false);
  const operand = decodeAst(parseBoundedJson(JSON.stringify({schema: 1, nodes: [{kind: "name", name: "allowed_models"}]})));
  // A list is no value of a char field: the condition is refused, not guessed.
  const code: Field = {...models, kind: "char"};
  expect(() => effectiveField({...field, modifiers: {readonly: null, required: null, invisible: operand}}, [field, code], values)).toThrowError(expect.objectContaining({kind: "validation", message: "Cannot evaluate invisible for Name: Field allowed_models cannot be used in a button expression."}));
});

test("a condition tests whether a JSON field holds something", () => {
  const document: Field = {...field, name: "document", kind: "text"};
  const empty = decodeAst(parseBoundedJson(JSON.stringify({schema: 1, nodes: [{kind: "name", name: "document"}, {kind: "unary", op: "not", operand: 0}]})));
  const hidden = (value: unknown): boolean => effectiveField({...field, modifiers: {readonly: null, required: null, invisible: empty}}, [field, document], {document: value}).invisible === true;
  // An `id` inside a document is a value like any other, not a link to a record.
  for (const filled of [{lines: [{date: "2025-01-31", amount: "10.00"}]}, [{id: 7}], {"4": 100}, {id: 0, state: "draft"}]) expect(hidden(filled)).toBe(false);
  for (const nothing of [false, null, undefined, {}, []]) expect(hidden(nothing)).toBe(true);
  let deep: unknown = []; for (let level = 0; level < 17; level++) deep = [deep];
  for (const large of [deep, Array(4096).fill(1)]) expect(() => hidden(large)).toThrowError(expect.objectContaining({kind: "validation", message: "Cannot evaluate invisible for Name: Field document is too large or too deeply nested to be used in a condition."}));
});

test("scalar operands keep server readonly restrictions", () => {
  const operand = decodeAst(parseBoundedJson(JSON.stringify({schema: 1, nodes: [{kind: "name", name: "name"}]})));
  const effective = effectiveField({...field, readonly: true, modifiers: {readonly: boolean(false), required: operand, invisible: null}}, [field], {name: "configured"});
  expect(effective).toMatchObject({readonly: true, required: true});
});
