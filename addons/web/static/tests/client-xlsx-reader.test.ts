/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// @vitest-environment node
import { expect, test } from "vitest";
import { makeZip, workbookParts, worksheet } from "../../../../web/testing/xlsx-fixture.ts";
import { readWorkbook } from "../src/client/xlsx-parser.js";
import { MAX_TEXT, XLSX_BYTES } from "../src/client/xlsx-preview.js";

const sheet = "xl/worksheets/sheet1.xml";

test.each([true, false])("read a real XLSX package, DEFLATE %s, preserving gaps and only cached results", async compressed => {
  const input = makeZip(workbookParts(), compressed);
  const result = await readWorkbook(input);
  expect(result.names).toEqual(["Overview", "Details"]);
  expect(result.selected).toBe("Overview");
  expect(result.rows[0]).toEqual(["1", undefined, "Plain & simple", "2", "[No cached value]"]);
  expect(result.formulas).toBe(true);
  expect(result.truncated).toBe(false);
  const details = await readWorkbook(input, "Details");
  expect(details.rows[0]?.[0]).toBe('<img src="https://example.invalid/">');
  expect(details.rows[0]?.[25]).toBe("TRUE");
  expect(details.rows[0]).toHaveLength(26);
  expect(details.truncated).toBe(true);
  await expect(readWorkbook(input, "Missing")).rejects.toThrow();
});

test("cut off rows, late columns and long strings without trusting dimensions or allocating sparse ranges", async () => {
  const large = await readWorkbook(makeZip(workbookParts(11000)));
  expect(large.truncated).toBe(true);
  expect(large.rows).toHaveLength(100);
  expect(large.rows[99]).toEqual(["100"]);
  const parts = workbookParts();
  parts[sheet] = worksheet(`<row r="4"><c r="B4" t="inlineStr"><is><t>${"a".repeat(MAX_TEXT + 1)}</t></is></c></row>
    <row r="1048576"><c r="XFD1048576"><v>7</v></c></row>`);
  const sparse = await readWorkbook(makeZip(parts));
  expect(sparse.columns).toBe(2);
  expect(sparse.rows).toHaveLength(100);
  expect(sparse.rows[3]?.[1]).toBe("a".repeat(MAX_TEXT) + "…");
  expect(sparse.truncated).toBe(true);
});

test("hidden and unsupported sheets are not exposed", async () => {
  const parts = workbookParts();
  const book = "xl/workbook.xml";
  parts[book] = parts[book]!.replace('name="Details"', 'name="Details" state="veryHidden"');
  expect((await readWorkbook(makeZip(parts))).names).toEqual(["Overview"]);
  await expect(readWorkbook(makeZip(parts), "Details")).rejects.toThrow();
});

test("reject broken, oversized, encrypted or mislabeled packages before use", async () => {
  const parts = workbookParts(), encrypted = makeZip(parts), corrupt = makeZip(parts, false);
  const central = new DataView(encrypted.buffer).getUint32(encrypted.length - 6, true);
  encrypted[6] = encrypted[central + 8] = 1;
  corrupt[65] = 0;
  const falseSize = makeZip(parts), view = new DataView(falseSize.buffer);
  view.setUint32(22, 1, true); view.setUint32(central + 24, 1, true);
  for (const input of [
    new Uint8Array(0), new Uint8Array(XLSX_BYTES + 1), encrypted, corrupt, falseSize,
    makeZip({ "ignored.txt": "plain archive" }), makeZip({ ...parts, "xl/vbaProject.bin": "no" }),
    makeZip({ ...parts, "xl/externalLinks/externalLink1.xml": "no" }),
    makeZip({ ...parts, "../xl/workbook.xml": "no" }),
    makeZip({ ...parts, "[Content_Types].xml": parts["[Content_Types].xml"]!.replace("sheet.main+xml", "macroEnabled.main+xml") }),
    makeZip({ ...parts, "xl/_rels/workbook.xml.rels": parts["xl/_rels/workbook.xml.rels"]!.replace("worksheets/sheet1.xml", "https://example.invalid/") }),
  ]) await expect(readWorkbook(input)).rejects.toThrow();
});

test("reject invalid cell references, XML, excessive depth, oversized text and bad string indices", async () => {
  const parts = workbookParts();
  for (const xml of [
    "<worksheet>", '<!DOCTYPE worksheet [<!ENTITY f "text">]>' + worksheet("<row/>"),
    worksheet("<row>".repeat(80)), worksheet("<a>".repeat(65) + "</a>".repeat(65)),
    worksheet('<row><c r="A2"/></row>'), worksheet('<row><c r="XFE1"/></row>'),
    worksheet('<row><c t="s"><v>5</v></c></row>'), worksheet('<row><c t="unsafe"/></row>'),
    worksheet(`<row><c t="str"><v>${"a".repeat(32769)}</v></c></row>`),
  ]) await expect(readWorkbook(makeZip({ ...parts, [sheet]: xml }))).rejects.toThrow();
});
