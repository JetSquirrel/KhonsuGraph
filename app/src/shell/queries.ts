/** The queries the home page writes, and which node types its overview names. Nothing here touches the window. */
import type { GraphSchema } from "../types";

/** Node types named on the home page; the sidebar lists them all. */
const OVERVIEW_LABELS = 8;

export function browseQuery(): string {
  return "MATCH (n)\nRETURN n\nLIMIT 100";
}

/**
 * A bounded sample for the canvas. A pattern with a relationship would find nothing in a graph that has
 * only nodes, and read as an empty graph.
 */
export function graphSampleQuery(relationships: number): string {
  return relationships === 0 ? "MATCH (n)\nRETURN n\nLIMIT 200" : "MATCH (n)-[r]->(m)\nRETURN n, r, m\nLIMIT 200";
}

/** A name as Cypher takes it: in backticks unless it is a plain identifier. */
function quoteIdent(name: string): string {
  return /^[A-Za-z_][A-Za-z0-9_]*$/.test(name) ? name : `\`${name.replace(/`/g, "``")}\``;
}

export function sampleForLabel(label: string): string {
  return `MATCH (n:${quoteIdent(label)})\nRETURN n\nLIMIT 100`;
}

/** The node types the overview names: the most used first, then by name. */
export function overviewLabels(found: GraphSchema): { shown: { name: string; count: number }[]; more: number } {
  const labels = [...found.labels].sort((a, b) => b.count - a.count || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  return { shown: labels.slice(0, OVERVIEW_LABELS), more: Math.max(labels.length - OVERVIEW_LABELS, 0) };
}
