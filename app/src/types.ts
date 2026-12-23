/** The shapes Rust sends: khonsu-core's own types as JSON. */

export type Language = "cypher" | "sql";

/** An integer beyond 2^53 is a `bigint` (see `native.ts`); write values out with its `toJson`. */
export type Json = null | boolean | number | bigint | string | Json[] | { [key: string]: Json };

export interface GraphInfo {
  path: string;
  /** The directory's name. */
  name: string;
  readOnly: boolean;
}

export interface GraphNode {
  id: number;
  labels: string[];
  properties: Record<string, Json>;
}

export interface GraphEdge {
  id: number;
  source: number;
  target: number;
  rel_type: string;
  properties: Record<string, Json>;
}

export interface GraphData {
  nodes: GraphNode[];
  edges: GraphEdge[];
}

export interface QueryResult {
  columns: string[];
  rows: Json[][];
  /** Rows HawDB returned before `max_rows` was applied. */
  row_count: number;
  truncated: boolean;
  elapsed_ms: number;
  /** Present when any cell holds a node or relationship. */
  graph?: GraphData;
  /** Present when the query was in the ontology's words. */
  semantic?: Meaning;
}

export interface LabelInfo {
  name: string;
  count: number;
  properties: string[];
}

export interface RelationshipTypeInfo {
  name: string;
  count: number;
  properties: string[];
  /** `[source label, target label]` pairs seen for this type. */
  patterns: [string, string][];
}

export interface TableInfo {
  name: string;
  columns: string[];
}

export interface GraphSchema {
  node_count: number;
  relationship_count: number;
  labels: LabelInfo[];
  relationship_types: RelationshipTypeInfo[];
  tables: TableInfo[];
}

/** A concept or relationship of the ontology that the open graph holds (`khonsu_core::ontology::Held`). */
export interface Held {
  name: string;
  description: string;
  /** The graph's labels, or relationship types, a query in its name reads. */
  holds: string[];
  draft: boolean;
}

/** What the open graph's labels and relationship types mean (`khonsu_core::ontology::Overview`). */
export interface Ontology {
  labels: Record<string, string[]>;
  types: Record<string, string[]>;
  concepts: Held[];
  relationships: Held[];
}

/** What a query in the ontology's words ran as (`khonsu_core::semantic::Prepared`). */
export interface Meaning {
  statement: string;
  replacements: { written: string; kind: string; means: string; became: string[] }[];
}

export interface HistoryEntry {
  language: Language;
  text: string;
  graph: string;
  /** Unix seconds. */
  at: number;
  ok: boolean;
}

/** A data source (`khonsu_core::settings::Source`); the fields the lists show, the rest as Rust sent them. */
export interface Source {
  id: string;
  name: string;
  plugin: string;
  graph: string;
  config: Record<string, Json>;
  secret_keys: string[];
  [key: string]: unknown;
}

/** A query as an investigation saves it. */
export interface SavedQuery {
  language: string;
  text: string;
}

export interface QueryStats {
  elapsedMs: number;
  rows: number;
  nodes: number;
  edges: number;
}
