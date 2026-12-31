/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// Shared by the viewer and its isolated reader. A workbook never supplies code, URLs or markup.
export const XLSX_MIME = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
export const XLSX_BYTES = 8 * 1024 * 1024;
export const MAX_ROWS = 100, MAX_COLUMNS = 26, MAX_TEXT = 512;

export interface SheetPreview {
  names: string[];
  selected: string;
  rows: string[][];
  columns: number;
  truncated: boolean;
  formulas: boolean;
}
export type PreviewResult = SheetPreview | "invalid" | "limit" | "unsupported";
