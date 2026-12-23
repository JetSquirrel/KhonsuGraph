/**
 * The results grid's arithmetic, shared with pages' tables: fitting a column to its text and
 * sorting rows by a column.
 */
import type { Json } from "../types";

/** Parse a rendered cell back to a number, tolerating thousands separators. */
export function parseNumber(cell: string): number | null {
  const text = cell.includes(",") ? cell.replaceAll(",", "") : cell;
  if (text.trim() === "") return null;
  const n = Number(text);
  return Number.isNaN(n) ? null : n;
}

/** A cell's padding on each side, header and body alike. */
export const CELL_PADDING_X = 10;

/**
 * Advance of one narrow character in the table's monospace cell font; a wide (CJK, fullwidth) character
 * takes two. An estimate made without measuring text, so it errs a little wide rather than clip.
 */
const CELL_CHAR_WIDTH = 8.4;
/** A fitted column is never narrower than this, so short values and one-letter headers still leave room to grab the resize handle. */
const MIN_FIT_WIDTH = 80;
/** Nor wider than this: one long cell must not push every other column off screen. The rest ellipsizes, and the column can still be dragged wider. */
const MAX_FIT_WIDTH = 360;
/** Rows sampled to fit a column: the first few hundred are what the person sees first. */
const FIT_SAMPLE_ROWS = 200;

/** Whether a character takes two columns of a monospace font: CJK, Hangul, kana, fullwidth forms, emoji. */
function isWide(code: number): boolean {
  return (
    (code >= 0x1100 && code <= 0x115f) ||
    (code >= 0x2e80 && code <= 0xa4cf) ||
    (code >= 0xac00 && code <= 0xd7a3) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0xfe30 && code <= 0xfe4f) ||
    (code >= 0xff00 && code <= 0xff60) ||
    (code >= 0xffe0 && code <= 0xffe6) ||
    (code >= 0x1f300 && code <= 0x1faff) ||
    (code >= 0x20000 && code <= 0x3fffd)
  );
}

/** Monospace columns `text` occupies on its widest line. */
export function displayColumns(text: string): number {
  let widest = 0;
  for (const line of text.split("\n")) {
    let columns = 0;
    for (const char of line) columns += isWide(char.codePointAt(0)!) ? 2 : 1;
    widest = Math.max(widest, columns);
  }
  return widest;
}

/**
 * Width for column `col` of `rows` that shows its header and sampled cells unclipped, within
 * [`MIN_FIT_WIDTH`, `MAX_FIT_WIDTH`]. `extra` is room the cell spends on something besides its text, such
 * as a sort button. Columns that together exceed the viewport scroll horizontally.
 */
export function fitColumnWidth(header: string, rows: string[][], col: number, extra = 0): number {
  const chrome = CELL_PADDING_X * 2 + extra;
  const width = (columns: number) => Math.min(MAX_FIT_WIDTH, Math.max(MIN_FIT_WIDTH, columns * CELL_CHAR_WIDTH + chrome));
  let fitted = width(displayColumns(header));
  for (let i = 0; i < rows.length && i < FIT_SAMPLE_ROWS; i++) {
    // Once capped, scanning more cells cannot change the width.
    if (fitted >= MAX_FIT_WIDTH) break;
    const cell = rows[i][col];
    if (cell !== undefined) fitted = Math.max(fitted, width(displayColumns(cell)));
  }
  return fitted;
}

/** Whether every value of column `col` that is there is a number: such a column aligns right and sorts by value. */
export function isNumericColumn(rows: Json[][], col: number, sample = rows.length): boolean {
  let seen = false;
  for (let i = 0; i < rows.length && i < sample; i++) {
    const value = rows[i][col];
    if (value === null || value === undefined) continue;
    if (typeof value !== "number" && typeof value !== "bigint") return false;
    seen = true;
  }
  return seen;
}

/**
 * The rows' indexes in the order a sort by column `col` shows them. A numeric column sorts by value, the
 * others by their text; a `NULL` comes last either way.
 */
export function sortedRows(cells: string[][], col: number, direction: "ascending" | "descending" | null, numeric: boolean): number[] {
  const order = cells.map((_, ix) => ix);
  if (direction === null) return order;
  const cell = (row: number) => {
    const text = cells[row]?.[col];
    return text === undefined || text === "NULL" ? null : text;
  };
  const compare = (a: string, b: string) => {
    if (numeric) {
      const [x, y] = [parseNumber(a), parseNumber(b)];
      if (x !== null && y !== null && x !== y) return x - y;
      // Two integers past 2^53 can parse to one number and still differ.
      if (/^-?\d+$/.test(a) && /^-?\d+$/.test(b)) return BigInt(a) < BigInt(b) ? -1 : BigInt(a) > BigInt(b) ? 1 : 0;
      if (x !== null && y !== null) return 0;
    }
    return a < b ? -1 : a > b ? 1 : 0;
  };
  const descending = direction === "descending";
  return order.sort((a, b) => {
    const [x, y] = [cell(a), cell(b)];
    if (x !== null && y !== null) return (descending ? compare(y, x) : compare(x, y)) || a - b;
    if (x !== null) return -1;
    if (y !== null) return 1;
    return a - b;
  });
}

export function startsWithIgnoreCase(name: string, prefixLower: string): boolean {
  return name.toLowerCase().startsWith(prefixLower);
}
