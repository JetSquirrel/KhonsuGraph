/**
 * Where everything on a page goes: a page's `root` with the width and height each part gets.
 *
 * A row shares its width by `size`; a column gives each part the height its content asks for, and what is
 * left of the window to the parts that can use it. A page whose content asks for more than the window has
 * scrolls, rather than everything squeezed into one screen.
 */
import { displayColumns } from "../workspace/grid";
import type { Block, Layout, Result } from "./store";

/** What a block's content asks for when nothing about it says more. */
const TABLE_DEFAULT = 300;
/** A force layout spreads about as far down as across, so a short, wide panel would draw it small. */
const GRAPH_DEFAULT = 380;
const FINDINGS_DEFAULT = 420;
const CARD_DEFAULT = 92;
/** A card with a note under its value needs a line more. */
const CARD_NOTED = 112;
/** A text panel's measures: padding and gaps, the title's line, one line of words, and one character's average width. */
const TEXT_PADDING = 30;
const TEXT_TITLE = 34;
const TEXT_LINE = 24;
const TEXT_CHAR = 8.5;
const TEXT_LEAST = 76;
/** A `steps` block's title, and the gap between two of its lines. */
const STEPS_TITLE = 32;
const STEPS_GAP = 6;
/** The least a part can be dragged to. */
const LEAST = 60;
/** A stack's row of tabs. */
export const TABS_HEIGHT = 36;
/** The space between two blocks' cards, and between the cards and the tab's edges. */
export const PAGE_GAP = 8;
/** A block card's corner radius. */
export const PANEL_RADIUS = 8;
/** A card's inset from its border, each side. */
export const CARD_INSET = 14;
/**
 * What a card's share of the width loses before its value: the inset and border on both sides, and the
 * page gap around the card.
 */
export const CARD_PADDING = 2 * (CARD_INSET + 1) + PAGE_GAP;
/** A card value's font size: as large as this, and never smaller than the floor — past that, a value that still does not fit is cut off. */
export const CARD_VALUE_MAX = 32;
export const CARD_VALUE_MIN = 14;

/**
 * A table block's chrome around its rows — title, header row, padding — and one row's height, for sizing
 * a row of tables to its content.
 */
const TABLE_CHROME = 76;
export const TABLE_ROW = 30;

/**
 * The font size at which `value` fits across `room` points. Digits and separators are about 0.6em wide
 * in the UI font; a wide (CJK) character counts double. Without a layout yet, full size.
 */
export function cardValueSize(value: string, room: number | null): number {
  if (room === null || room <= 0) return CARD_VALUE_MAX;
  const ems = Math.max(displayColumns(value), 1) * 0.6;
  return Math.min(CARD_VALUE_MAX, Math.max(CARD_VALUE_MIN, room / ems));
}

/** Lines `text` takes across `room` points. */
const linesOf = (text: string, room: number) => {
  const perLine = Math.max(room / TEXT_CHAR, 8);
  return text.split("\n").reduce((sum, line) => sum + Math.max(Math.ceil(displayColumns(line) / perLine), 1), 0);
};

/** The height a block's content asks for at `width`, the gap around its card included. */
function blockHeight(block: Block, result: Result | undefined, width: number): number {
  const room = width - 2 * (CARD_INSET + 1) - PAGE_GAP;
  const title = block.title === "" ? 0 : TEXT_TITLE;
  switch (block.kind) {
    case "text":
      return PAGE_GAP + Math.max(TEXT_LEAST, TEXT_PADDING + title + (block.text === null ? 0 : linesOf(block.text, room) * TEXT_LINE));
    case "steps":
      return PAGE_GAP + TEXT_PADDING + (block.title === "" ? 0 : STEPS_TITLE) + block.items.reduce((sum, item) => sum + linesOf(item, room - 28) * TEXT_LINE + STEPS_GAP, 0);
    case "card":
      return PAGE_GAP + (block.note !== null ? CARD_NOTED : CARD_DEFAULT);
    case "graph":
      return PAGE_GAP + GRAPH_DEFAULT;
    case "findings":
      return PAGE_GAP + FINDINGS_DEFAULT;
    default:
      // A short table is as tall as its rows; a truncated result carries a banner above them.
      if (block.failure || !result) return PAGE_GAP + TABLE_DEFAULT;
      return PAGE_GAP + Math.min(TABLE_CHROME + (result.rows.length + (result.truncated ? 1 : 0)) * TABLE_ROW, TABLE_DEFAULT);
  }
}

/** One part of the page with the size it was given. */
export interface Box {
  /** The part's key: unique on its page, and the same as long as the layout is. */
  key: string;
  kind: Layout["kind"];
  width: number;
  height: number;
  /** The least its height may be dragged to. */
  least: number;
  block: Block | null;
  /** What a stack calls it. */
  title: string;
  /** A card's value size: the smallest any card beside it needs, so a row of numbers reads as one. */
  cardSize: number;
  children: Box[];
}

/** Lays pages out over what their blocks hold. */
export function solve(root: Layout, blocks: Block[], results: Record<string, Result>, width: number, height: number): Box {
  const byName = new Map(blocks.map((block) => [block.name, block]));
  const blockOf = (part: Layout) => (part.block === undefined ? null : (byName.get(part.block) ?? null));

  /** Each child of a row's width. A width in points is kept unless they alone overflow the row. */
  const widths = (row: Layout, room: number): number[] => {
    const parts = row.children ?? [];
    const fixed = parts.reduce((sum, part) => sum + (part.size?.px ?? 0), 0);
    const shares = parts.reduce((sum, part) => sum + (part.size?.px ? 0 : (part.size?.weight ?? 1)), 0);
    const scale = shares === 0 ? room / Math.max(fixed, 1) : Math.min(1, (room * 0.8) / Math.max(fixed, 1));
    const left = Math.max(room - fixed * scale, 0);
    return parts.map((part) => (part.size?.px ? part.size.px * scale : (left * (part.size?.weight ?? 1)) / shares));
  };

  /** The height a part asks for at `room` points across. */
  const asks = (part: Layout, room: number): number => {
    const parts = part.children ?? [];
    if (part.kind === "block") {
      const block = blockOf(part);
      return block ? blockHeight(block, results[block.query], room) : 0;
    }
    if (part.kind === "column") return parts.reduce((sum, child) => sum + (child.size?.px ?? asks(child, room)), 0);
    if (part.kind === "stack") return TABS_HEIGHT + Math.max(0, ...parts.map((child) => asks(child, room)));
    const across = widths(part, room);
    return Math.max(0, ...parts.map((child, ix) => asks(child, across[ix])));
  };

  /** How well a part uses height it did not ask for: a graph or a list of findings, then a table; words and numbers do not. */
  const uses = (part: Layout): number => {
    if (part.kind !== "block") return Math.max(0, ...(part.children ?? []).map(uses));
    const kind = blockOf(part)?.kind;
    return kind === "graph" || kind === "findings" ? 2 : kind === "table" ? 1 : 0;
  };

  const heights = (column: Layout, across: number, room: number): number[] => {
    const parts = column.children ?? [];
    const base = parts.map((part) => part.size?.px ?? asks(part, across));
    const extra = room - base.reduce((sum, h) => sum + h, 0);
    if (extra < 0) return base.map((h) => (h * room) / (room - extra));
    // What is left goes by weight where the page gives any, and otherwise to what can best use it.
    const open = parts.map((part) => (part.size?.px ? 0 : (part.size?.weight ?? 0)));
    const best = Math.max(0, ...parts.map((part) => (part.size?.px ? 0 : uses(part))));
    const shares = open.some((share) => share > 0) ? open : parts.map((part) => (best > 0 && !part.size?.px && uses(part) === best ? 1 : 0));
    const total = shares.reduce((sum, share) => sum + share, 0);
    return base.map((h, ix) => (total === 0 ? h : h + (extra * shares[ix]) / total));
  };

  const place = (part: Layout, across: number, down: number, cardSize: number | null): Box => {
    const parts = part.children ?? [];
    const block = blockOf(part);
    let children: Box[] = [];
    if (part.kind === "row") {
      const each = widths(part, across);
      const cards = parts.flatMap((child, ix) => {
        const held = blockOf(child);
        return held?.kind === "card" ? [cardValueSize(held.card ?? "", each[ix] - CARD_PADDING)] : [];
      });
      children = parts.map((child, ix) => place(child, each[ix], down, Math.min(CARD_VALUE_MAX, ...cards)));
    } else if (part.kind === "column") {
      const each = heights(part, across, down);
      children = parts.map((child, ix) => place(child, across, each[ix], null));
    } else if (part.kind === "stack") {
      children = parts.map((child) => place(child, across, Math.max(down - TABS_HEIGHT, 0), null));
    }
    return {
      key: part.key,
      kind: part.kind,
      width: across,
      height: down,
      least: Math.min(LEAST, down),
      block,
      title: part.title ?? "",
      cardSize: cardSize ?? cardValueSize(block?.card ?? "", across - CARD_PADDING),
      children,
    };
  };

  return place(root, width, Math.max(height, asks(root, width)), null);
}
