/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
import { XLSX_BYTES } from "./xlsx-preview.js";

export function requireValid(condition: unknown, reason: "invalid" | "limit" | "unsupported" = "invalid"): asserts condition {
  if (!condition) throw new Error(reason);
}

const crcTable = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let i = 0; i < 8; i++) n = (n >>> 1) ^ (n & 1 ? 0xedb88320 : 0);
  return n;
});

interface Part { start: number; end: number; expanded: number; crc: number; method: number }

/** Read only stored and DEFLATE parts of a single-volume, standard ZIP. No extraction to paths.
 * Check the directory, local headers and ranges before expanding any bytes. */
export function openArchive(bytes: Uint8Array<ArrayBuffer>): (path: string) => Promise<string> {
  requireValid(bytes.length <= XLSX_BYTES, "limit");
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const u16 = (at: number): number => view.getUint16(at, true);
  const u32 = (at: number): number => view.getUint32(at, true);
  const utf8 = new TextDecoder("utf-8", { fatal: true });
  requireValid(bytes.length >= 22 && u32(0) === 0x04034b50);
  let trailer = bytes.length - 22;
  while (trailer > 0 && trailer >= bytes.length - 65557 && u32(trailer) !== 0x06054b50) trailer--;
  requireValid(trailer > 0 && u32(trailer) === 0x06054b50 && trailer + 22 + u16(trailer + 20) === bytes.length);
  const count = u16(trailer + 10), directory = u32(trailer + 16);
  requireValid(!u32(trailer + 4) && u16(trailer + 8) === count && directory + u32(trailer + 12) === trailer);
  requireValid(count <= 256, "limit");
  const parts = new Map<string, Part>();
  let offset = directory, total = 0;
  for (let i = 0; i < count; i++) {
    requireValid(offset + 46 <= trailer && u32(offset) === 0x02014b50 && !u16(offset + 34));
    const header = u32(offset + 42), flags = u16(offset + 8), method = u16(offset + 10);
    const compressed = u32(offset + 20), expanded = u32(offset + 24), crc = u32(offset + 16);
    const length = u16(offset + 28), nameStart = offset + 46;
    offset = nameStart + length + u16(offset + 30) + u16(offset + 32);
    // Reject encryption, ZIP64 offsets, unknown flags and compression methods.
    requireValid((flags & ~0x080e) === 0 && (method === 0 || method === 8), "unsupported");
    requireValid(offset <= trailer && length > 0 && length <= 512 && header + 30 < directory);
    const path = utf8.decode(bytes.subarray(nameStart, nameStart + length));
    requireValid(!parts.has(path) && !path.startsWith("/") && !path.includes("..") && !/[\\\x00-\x1f:]/.test(path));
    requireValid(!/(?:^|\/)(?:vbaProject\.bin|macrosheets|activeX|externalLinks)(?:\/|$)/i.test(path), "unsupported");
    requireValid(u32(header) === 0x04034b50 && flags === u16(header + 6) && method === u16(header + 8) && length === u16(header + 26));
    requireValid((flags & 8) || (crc === u32(header + 14) && compressed === u32(header + 18) && expanded === u32(header + 22)));
    const start = header + 30 + length + u16(header + 28), end = start + compressed;
    requireValid(end <= directory && utf8.decode(bytes.subarray(header + 30, header + 30 + length)) === path);
    requireValid(method !== 0 || compressed === expanded);
    total += expanded;
    requireValid(expanded <= 12 * 1024 * 1024 && total <= 32 * 1024 * 1024, "limit");
    parts.set(path, { start, end, expanded, crc, method });
  }
  requireValid(offset === trailer);
  return async path => {
    const part = parts.get(path);
    requireValid(part);
    parts.delete(path);
    const { start, end, expanded } = part;
    let data = bytes.subarray(start, end);
    if (part.method === 8) {
      const out = new Uint8Array(expanded);
      // Bound input chunks too. A single highly compressed chunk can otherwise enqueue a huge output.
      let at = start, written = 0;
      const stream = new ReadableStream<Uint8Array<ArrayBuffer>>({
        pull(controller) {
          if (at === end) { controller.close(); return; }
          const next = Math.min(end, at + 4096);
          controller.enqueue(bytes.subarray(at, next));
          at = next;
        },
      });
      const reader = stream.pipeThrough(new DecompressionStream("deflate-raw")).getReader();
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        if (written + value.length > expanded) { await reader.cancel(); throw new Error("limit"); }
        out.set(value, written); written += value.length;
      }
      requireValid(written === expanded);
      data = out;
    }
    let crc = 0xffffffff;
    for (const byte of data) crc = (crc >>> 8) ^ crcTable[(crc ^ byte) & 255]!;
    requireValid(((crc ^ 0xffffffff) >>> 0) === part.crc);
    return utf8.decode(data);
  };
}
