/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// Synthetic inputs shared by the reader tests and the Chromium attachment fixture.
import { Buffer } from "node:buffer";
import { crc32, deflateRawSync } from "node:zlib";

const doc = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const pkg = "http://schemas.openxmlformats.org/package/2006/";
const ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const mime = "application/vnd.openxmlformats-officedocument.spreadsheetml.";
const relation = (id: number, type: string, path: string) =>
  `<Relationship Id="rId${id}" Type="${doc}/${type}" Target="${path}"/>`;
export function worksheet(rows: string): string {
  return `<worksheet xmlns="${ns}"><sheetData>${rows}</sheetData></worksheet>`;
}

export function workbookParts(rows = 2): Record<string, string> {
  const lines = Array.from({ length: rows }, (_, i) =>
    `<row r="${i + 1}"><c r="A${i + 1}"><v>${i + 1}</v></c>${i ? "" : '<c r="C1" t="s"><v>0</v></c><c r="D1"><f>A1+1</f><v>2</v></c><c r="E1"><f>SUM(A1)</f></c>'}</row>`);
  return {
    "[Content_Types].xml": `<Types xmlns="${pkg}content-types">
      <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
      <Default Extension="xml" ContentType="application/xml"/>
      <Override PartName="/xl/workbook.xml" ContentType="${mime}sheet.main+xml"/>
      <Override PartName="/xl/sharedStrings.xml" ContentType="${mime}sharedStrings+xml"/>
      <Override PartName="/xl/worksheets/sheet1.xml" ContentType="${mime}worksheet+xml"/>
      <Override PartName="/xl/worksheets/sheet2.xml" ContentType="${mime}worksheet+xml"/>
      </Types>`,
    "_rels/.rels": `<Relationships xmlns="${pkg}relationships">${relation(1,"officeDocument","xl/workbook.xml")}</Relationships>`,
    "xl/workbook.xml": `<workbook xmlns="${ns}" xmlns:r="${doc}"><sheets>
      <sheet name="Overview" sheetId="1" r:id="rId1"/><sheet name="Details" sheetId="2" r:id="rId2"/>
      </sheets></workbook>`,
    "xl/_rels/workbook.xml.rels": `<Relationships xmlns="${pkg}relationships">
      ${relation(1,"worksheet","worksheets/sheet1.xml")}${relation(2,"worksheet","/xl/worksheets/sheet2.xml")}
      ${relation(3,"sharedStrings","sharedStrings.xml")}</Relationships>`,
    "xl/sharedStrings.xml": `<sst xmlns="${ns}"><si><r><t>Plain </t></r><r><t>&amp; simple</t></r></si></sst>`,
    "xl/worksheets/sheet1.xml": worksheet(lines.join("")),
    "xl/worksheets/sheet2.xml": worksheet('<row><c t="inlineStr"><is><t>&lt;img src="https://example.invalid/"&gt;</t></is></c><c r="Z1" t="b"><v>1</v></c><c r="AA1"><v>53</v></c></row>'),
  };
}

export function makeZip(parts: Record<string, string>, compress = true): Uint8Array<ArrayBuffer> {
  const entries: Buffer[] = [], central: Buffer[] = [];
  let offset = 0;
  for (const [path, text] of Object.entries(parts)) {
    const name = Buffer.from(path), xml = Buffer.from(text);
    const data = compress ? deflateRawSync(xml) : xml;
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50); local.writeUInt16LE(20, 4); local.writeUInt16LE(compress ? 8 : 0, 8);
    local.writeUInt32LE(crc32(xml), 14); local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(xml.length, 22); local.writeUInt16LE(name.length, 26);
    entries.push(local, name, data);
    const record = Buffer.alloc(46);
    record.writeUInt32LE(0x02014b50); record.writeUInt16LE(20, 4); local.copy(record, 6, 4, 30);
    record.writeUInt32LE(offset, 42);
    central.push(record, name);
    offset += local.length + name.length + data.length;
  }
  const directory = Buffer.concat(central);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50); end.writeUInt16LE(central.length / 2, 8); end.writeUInt16LE(central.length / 2, 10);
  end.writeUInt32LE(directory.length, 12); end.writeUInt32LE(offset, 16);
  return new Uint8Array(Buffer.concat([...entries, directory, end]));
}
