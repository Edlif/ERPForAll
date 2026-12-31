/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { SaxesParser, type SaxesTagNS } from "saxes";
import { openArchive, requireValid } from "./xlsx-archive.js";
import { MAX_COLUMNS, MAX_ROWS, MAX_TEXT, type SheetPreview } from "./xlsx-preview.js";

const BOOK = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE = "http://schemas.openxmlformats.org/package/2006/";
const TYPE = "application/vnd.openxmlformats-officedocument.spreadsheetml.";

interface Events {
  open?: (tag: SaxesTagNS, parent: string) => void;
  text?: (value: string, tag: string, parent: string) => void;
  close?: (tag: string, parent: string) => void;
}

/** Do not materialize an XML tree. Only direct children in the part's own namespace are data. */
function parse(xml: string, ns: string, root: string, events: Events): void {
  const parser = new SaxesParser({ xmlns: true });
  const path: string[] = [];
  let attributes = 0, nodes = 0;
  parser.on("doctype", () => { throw new Error("unsupported"); });
  parser.on("opentagstart", () => { attributes = 0; });
  parser.on("attribute", a => requireValid(++attributes <= 128 && a.value.length <= 32768, "limit"));
  parser.on("opentag", tag => {
    requireValid(++nodes <= 800000 && path.length < 64, "limit");
    if (!path.length) requireValid(tag.local === root && tag.uri === ns);
    const parent = path.at(-1) ?? "";
    const relevant = tag.uri === ns && (!path.length || !!parent);
    if (relevant) events.open?.(tag, parent);
    path.push(relevant ? tag.local : "");
  });
  const text = (s: string): void => {
    if (path.at(-1)) events.text?.(s, path.at(-1)!, path.at(-2) ?? "");
  };
  parser.on("text", text);
  parser.on("cdata", text);
  parser.on("closetag", () => {
    const name = path.pop();
    if (name) events.close?.(name, path.at(-1) ?? "");
  });
  parser.write(xml).close();
}

function attr(tag: SaxesTagNS, name: string): string {
  const value = tag.attributes[name]?.value;
  requireValid(value);
  return value;
}

function relationships(xml: string): Map<string, { type: string; target: string }> {
  const rels = new Map<string, { type: string; target: string }>();
  parse(xml, PACKAGE + "relationships", "Relationships", {
    open(tag, parent) {
      if (parent !== "Relationships" || tag.local !== "Relationship") return;
      const id = attr(tag, "Id"), type = attr(tag, "Type"), target = attr(tag, "Target");
      requireValid(!rels.has(id) && rels.size < 256);
      requireValid((tag.attributes["TargetMode"]?.value ?? "Internal") === "Internal" && !/[:\\]|\.\.|^\/\//.test(target), "unsupported");
      rels.set(id, { type, target });
    },
  });
  return rels;
}

function strings(xml: string): string[] {
  const result: string[] = [];
  let value = "";
  parse(xml, BOOK, "sst", {
    text(text, tag, parent) {
      if (tag === "t" && (parent === "si" || parent === "r")) value += text;
      requireValid(value.length <= 32768, "limit");
    },
    close(name, parent) {
      if (name !== "si" || parent !== "sst") return;
      requireValid(result.length < 100000, "limit");
      result.push(value); value = "";
    },
  });
  return result;
}

function cellText(kind: string, value: string, shared: string[]): string {
  switch (kind) {
    case "s": {
      requireValid(/^\d+$/.test(value));
      const result = shared[Number(value)];
      requireValid(result !== undefined);
      return result;
    }
    case "b":
      requireValid(value === "1" || value === "0");
      return value === "1" ? "TRUE" : "FALSE";
    case "n":
      requireValid(!value || (value.trim() && Number.isFinite(Number(value))));
      return value;
    case "inlineStr": case "str": case "e": case "d": return value;
    default: throw new Error("unsupported");
  }
}

function readSheet(xml: string, shared: string[], sheet: SheetPreview): void {
  let row = 0, column = 0, cells = 0, rows = 0;
  let data = false, inRow = false, inCell = false, formula = false, kind = "", value = "";
  parse(xml, BOOK, "worksheet", {
    open(tag, parent) {
      if (tag.local === "sheetData") {
        requireValid(!data && parent === "worksheet"); data = true;
      } else if (tag.local === "row") {
        requireValid(parent === "sheetData" && !inRow);
        const next = Number(tag.attributes["r"]?.value ?? row + 1);
        requireValid(Number.isInteger(next) && next > row && next <= 1048576);
        requireValid(++rows <= 100000, "limit");
        row = next; column = 0; inRow = true;
        if (row > MAX_ROWS) sheet.truncated = true;
        while (sheet.rows.length < Math.min(row, MAX_ROWS)) sheet.rows.push([]);
      } else if (tag.local === "c") {
        requireValid(inRow && parent === "row" && !inCell);
        requireValid(++cells <= 250000, "limit");
        const ref = tag.attributes["r"]?.value;
        let next = column + 1;
        if (ref !== undefined) {
          const pos = /^([A-Z]{1,3})([1-9]\d{0,6})$/.exec(ref);
          requireValid(pos && Number(pos[2]) === row);
          next = 0;
          for (const ch of pos[1]!) next = next * 26 + ch.charCodeAt(0) - 64;
        }
        requireValid(next > column && next <= 16384);
        column = next; inCell = true; value = ""; formula = false;
        kind = tag.attributes["t"]?.value ?? "n";
      } else if (tag.local === "f" && parent === "c") formula = true;
    },
    text(text, tag, parent) {
      if (!inCell) return;
      if ((tag === "v" && parent === "c") || (kind === "inlineStr" && tag === "t" && (parent === "is" || parent === "r"))) value += text;
      requireValid(value.length <= 32768, "limit");
    },
    close(name) {
      if (name === "row") inRow = false;
      if (name !== "c") return;
      inCell = false;
      const text = formula && !value ? "[No cached value]" : cellText(kind, value, shared);
      if (row > MAX_ROWS || column > MAX_COLUMNS) { sheet.truncated = true; return; }
      if (formula) sheet.formulas = true;
      if (text.length > MAX_TEXT) sheet.truncated = true;
      sheet.columns = Math.max(sheet.columns, column);
      sheet.rows[row - 1]![column - 1] = text.length > MAX_TEXT ? text.slice(0, MAX_TEXT) + "…" : text;
    },
  });
  requireValid(data);
}

/** Only the requested visible worksheet is expanded. Ignore styles, drawings, links and calculation chains. */
export async function readWorkbook(bytes: Uint8Array<ArrayBuffer>, wanted?: string): Promise<SheetPreview> {
  const part = openArchive(bytes);
  const types = new Map<string, string>();
  parse(await part("[Content_Types].xml"), PACKAGE + "content-types", "Types", {
    open(tag) {
      if (tag.local !== "Override") return;
      const path = attr(tag, "PartName");
      requireValid(!types.has(path) && types.size < 256);
      types.set(path, attr(tag, "ContentType"));
    },
  });
  requireValid(types.get("/xl/workbook.xml") === TYPE + "sheet.main+xml", "unsupported");
  const roots = relationships(await part("_rels/.rels"));
  requireValid([...roots.values()].some(r => r.type === REL + "/officeDocument" && /^\/?xl\/workbook\.xml$/.test(r.target)));
  const rels = relationships(await part("xl/_rels/workbook.xml.rels"));
  const paths = new Map<string, string>();
  let count = 0;
  parse(await part("xl/workbook.xml"), BOOK, "workbook", {
    open(tag, parent) {
      if (tag.local !== "sheet" || parent !== "sheets") return;
      requireValid(++count <= 32, "limit");
      const name = attr(tag, "name");
      const id = Object.values(tag.attributes).find(a => a.uri === REL && a.local === "id")?.value;
      const rel = id && rels.get(id);
      requireValid(name.length <= 31 && !paths.has(name) && rel && rel.type === REL + "/worksheet");
      const path = rel.target.startsWith("/") ? rel.target.slice(1) : "xl/" + rel.target;
      requireValid(path.startsWith("xl/worksheets/") && types.get("/" + path) === TYPE + "worksheet+xml");
      if ((tag.attributes["state"]?.value ?? "visible") === "visible") paths.set(name, path);
    },
  });
  const names = [...paths.keys()], selected = wanted ?? names[0];
  requireValid(selected && paths.has(selected));
  const stringsRel = [...rels.values()].find(r => r.type === REL + "/sharedStrings");
  if (stringsRel) requireValid(["sharedStrings.xml", "/xl/sharedStrings.xml"].includes(stringsRel.target));
  const shared = stringsRel ? strings(await part("xl/sharedStrings.xml")) : [];
  const sheet: SheetPreview = { names, selected, rows: [], columns: 0, truncated: false, formulas: false };
  readSheet(await part(paths.get(selected)!), shared, sheet);
  return sheet;
}
