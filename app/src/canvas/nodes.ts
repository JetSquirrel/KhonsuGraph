/**
 * Results to canvas items: captions, groups, and the look a page `graph` gives its nodes.
 *
 * Plain functions of their arguments; the colors come in as functions too (`Colors`), so none of
 * this needs a theme to be tested.
 */
import type { GraphEdge as DrawnEdge, GraphNode as DrawnNode } from "nsh-graph";
import { toJson } from "../native";
import type { GraphEdge, GraphNode, Json } from "../types";

/**
 * A page `graph`'s data-driven look: the node property that colors the nodes, fixed colors for
 * some of its values, and the numeric property that sizes them. The fields are the `.page` spec's own
 * (`khonsu_page::model::Block`'s `color`, `colors` and `size_by`), as serde writes them.
 */
export interface NodeStyle {
  color?: string | null;
  /** Value and color: a name from `khonsu_page::model::GRAPH_COLORS` or `#rrggbb`. */
  colors?: [string, string][];
  size?: string | null;
}

/** How nodes are drawn: what `toNode` needs beside the node. */
export interface Look {
  /** The property shown as the caption, before the usual name-like ones. */
  caption: string | null;
  /** The property nodes are grouped by. */
  group: string | null;
  style: NodeStyle;
  /** Values of the color property in the order they were first seen; a value's palette slot is its place here. */
  colorSlots: readonly string[];
  /** The smallest and largest value of the size property on the canvas. */
  sizeRange: [number, number] | null;
}

/** Where `toNode` gets its colors: the palette and the theme, or stand-ins in a test. */
export interface Colors {
  /** A palette slot's color. */
  slot(slot: number): string;
  /** A node label's color. */
  label(label: string): string;
  /** A named color of a `graph`'s `colors` (`good`, `critical`, …), or null when there is none of that name. */
  named(name: string): string | null;
  /** The color of a node without a value for the color property. */
  muted(): string;
}

const CAPTION_KEYS = ["name", "title", "label", "display_name", "id", "key", "khonsu_id"];

export function caption(node: GraphNode, preferred: string | null): string {
  for (const key of preferred === null ? CAPTION_KEYS : [preferred, ...CAPTION_KEYS]) {
    const value = own(node.properties, key);
    if (typeof value === "string") return truncate(value, 26);
    if (typeof value === "number" || typeof value === "bigint" || typeof value === "boolean") return String(value);
  }
  return `${node.labels[0] ?? "node"} #${node.id}`;
}

/** `text` cut to `max` characters, the last an ellipsis when anything was cut. */
export function truncate(text: string, max: number): string {
  const chars = Array.from(text);
  return chars.length <= max ? text : `${chars.slice(0, max - 1).join("")}…`;
}

export function firstLabel(node: GraphNode): string {
  return node.labels[0] ?? "";
}

/** At most this many groups are offered; more is a name, not a grouping. */
const MAX_GROUPS = 60;

/** `node`'s value of `key` as a group id, when it is a plain value. */
export function groupValue(node: GraphNode, key: string): string | null {
  const value = own(node.properties, key);
  if (typeof value === "string") return value === "" ? null : value;
  if (typeof value === "number" || typeof value === "bigint" || typeof value === "boolean") return String(value);
  return null;
}

/**
 * Node properties worth grouping by: plain values that several nodes share, fewer distinct ones than
 * nodes. Provenance is left out.
 */
export function groupKeys(nodes: Iterable<GraphNode>): string[] {
  const seen = new Map<string, { count: number; values: Set<string> }>();
  let total = 0;
  for (const node of nodes) {
    total += 1;
    for (const key of Object.keys(node.properties)) {
      if (key.startsWith("khonsu_")) continue;
      const value = groupValue(node, key);
      if (value === null) continue;
      let entry = seen.get(key);
      if (!entry) seen.set(key, (entry = { count: 0, values: new Set() }));
      entry.count += 1;
      if (entry.values.size <= MAX_GROUPS) entry.values.add(value);
    }
  }
  return [...seen]
    .filter(([, { count, values }]) => values.size >= 2 && values.size <= MAX_GROUPS && values.size * 2 <= count && count * 2 >= total)
    .map(([key]) => key)
    .sort();
}

/**
 * Radii a sized node takes, in graph points: the smallest value gets the first, the largest the
 * second, and area follows the value between them.
 */
const SIZED_RADIUS: [number, number] = [6, 26];

/** A `#rrggbb` color from a `graph`'s `colors`, or null when it is not one. */
export function hexColor(name: string): string | null {
  return /^#[0-9a-fA-F]{6}$/.test(name) ? name : null;
}

export function number(node: GraphNode, key: string): number | null {
  const value = own(node.properties, key);
  if (typeof value === "number" || typeof value === "bigint") return Number(value);
  if (typeof value === "string") {
    const text = value.trim();
    if (text === "") return null;
    const parsed = Number(text);
    return Number.isNaN(parsed) ? null : parsed;
  }
  return null;
}

/**
 * The drawn node for `node`, colored like its label in the sidebar, or by its group when grouping and
 * it has a value for it. A color property wins over both: the group still gathers the node, the color
 * says its state. A node without a value for the color property is muted.
 */
export function toNode(node: GraphNode, look: Look, colors: Colors): DrawnNode<GraphNode> {
  const label = firstLabel(node);
  const drawn: DrawnNode<GraphNode> = { id: String(node.id), caption: caption(node, look.caption), category: label, data: node };
  const grouped = look.group === null ? null : groupValue(node, look.group);
  if (grouped !== null) drawn.group = grouped;
  const colorKey = look.style.color ?? null;
  if (colorKey !== null) {
    const value = groupValue(node, colorKey);
    if (value === null) {
      drawn.color = colors.muted();
    } else {
      const fixed = (look.style.colors ?? []).find(([of]) => of === value);
      const named = fixed ? colors.named(fixed[1]) : null;
      drawn.color = named ?? colors.slot(Math.max(0, look.colorSlots.indexOf(value)));
    }
  } else if (grouped === null) {
    drawn.color = colors.label(label);
  }
  const sizeKey = look.style.size ?? null;
  if (sizeKey !== null && look.sizeRange !== null) {
    const [low, high] = look.sizeRange;
    const value = number(node, sizeKey);
    if (value !== null && high > low) {
      const share = Math.sqrt(Math.min(1, Math.max(0, (value - low) / (high - low))));
      drawn.size = SIZED_RADIUS[0] + share * (SIZED_RADIUS[1] - SIZED_RADIUS[0]);
    }
  }
  return drawn;
}

/** The drawn edge for `edge`. Its id is the relationship's, so a selected edge maps back. */
export function toEdge(edge: GraphEdge): DrawnEdge<GraphEdge> {
  return { id: String(edge.id), from: String(edge.source), to: String(edge.target), caption: edge.rel_type, data: edge };
}

/** The relationship id of a drawn edge. */
export function edgeId(edge: { id?: string }): number | null {
  if (edge.id === undefined || !/^-?\d+$/.test(edge.id)) return null;
  return Number(edge.id);
}

/** Relationship ends that are not among the nodes: what a result left out. Sorted, each once. */
export function danglingEndpoints(nodes: readonly GraphNode[], edges: readonly GraphEdge[]): number[] {
  const known = new Set(nodes.map((node) => node.id));
  const missing = new Set<number>();
  for (const edge of edges) {
    for (const id of [edge.source, edge.target]) {
      if (!known.has(id)) missing.add(id);
    }
  }
  return [...missing].sort((a, b) => a - b);
}

/**
 * A property's value as text: nodes as `(:Label name #id)`, relationships as `[:TYPE #id] a→b`,
 * everything else as JSON would print it.
 */
export function valueText(value: Json): string {
  if (value === null) return "NULL";
  if (typeof value === "string") return value;
  if (Array.isArray(value)) {
    if (value.length > 0 && value.every((item) => item !== null && typeof item === "object" && !Array.isArray(item))) {
      return value.map(valueText).join(", ");
    }
    return toJson(value);
  }
  if (typeof value === "object") {
    const id = value._id;
    if (typeof id === "number" && Number.isInteger(id)) {
      if (Array.isArray(value.labels)) {
        const labels = value.labels.filter((label): label is string => typeof label === "string");
        const named = ["name", "title", "id", "key"].map((key) => own(value, key)).find((v) => v !== undefined && v !== null && typeof v !== "object");
        const text = named === undefined ? "" : ` ${typeof named === "string" ? named : toJson(named)}`;
        return `(:${labels.join(":")}${text} #${id})`;
      }
      if (typeof value.type === "string" && value.source_id !== undefined && value.target_id !== undefined) {
        return `[:${value.type} #${id}] ${toJson(value.source_id)}→${toJson(value.target_id)}`;
      }
    }
    return toJson(value);
  }
  return String(value);
}

/** A property of a record, and never something an object has of its own accord (`constructor`). */
function own(properties: Record<string, Json>, key: string): Json | undefined {
  return Object.prototype.hasOwnProperty.call(properties, key) ? properties[key] : undefined;
}
