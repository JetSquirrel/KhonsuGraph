/**
 * One query tab's results, as state: what the last run gave (rows, a plan, an error), which view shows it,
 * the grid's filter and sort, and the tab's graph canvas. `ResultsPanel.tsx` draws it.
 */
import { batch, signal, type Signal } from "nsh";
import type { DataTableSort } from "nsh/base";
import { createGraphCanvas, type GraphCanvas } from "../canvas";
import type { Json, QueryResult, SavedQuery } from "../types";

export type ResultView = "table" | "graph" | "plan";

/** A result as `query.run` answers it: with every cell as the grid's text. */
export interface RanResult extends QueryResult {
  cells: string[][];
}

/** A query's error as HawDB reported it, with the position it named. */
export interface QueryFailure {
  kind: string;
  message: string;
  line?: number;
  column?: number;
}

export type Content =
  | { kind: "empty" }
  | { kind: "running" }
  | { kind: "rows"; result: RanResult }
  | { kind: "plan"; plan: string }
  | { kind: "error"; error: QueryFailure };

export interface Results {
  content: Signal<Content>;
  view: Signal<ResultView>;
  /** What the grid's rows must contain to show. */
  filter: Signal<string>;
  sort: Signal<DataTableSort | null>;
  canvas: GraphCanvas;
}

export function createResults(): Results {
  return {
    content: signal<Content>({ kind: "empty" }),
    view: signal<ResultView>("table"),
    filter: signal(""),
    sort: signal<DataTableSort | null>(null),
    canvas: createGraphCanvas(),
  };
}

export function setRunning(results: Results) {
  results.content.set({ kind: "running" });
}

export function setResult(results: Results, result: RanResult) {
  batch(() => {
    results.filter.set("");
    results.sort.set(null);
    const view = results.view();
    if (result.graph) {
      if (result.graph.nodes.length === 0 && view === "graph") results.view.set("table");
      results.canvas.setData(result.graph);
    } else if (view === "graph") {
      results.view.set("table");
    }
    if (view === "plan") results.view.set("table");
    results.content.set({ kind: "rows", result });
  });
}

/** The query this result comes from, to keep if an investigation is saved. */
export function setQuery(results: Results, query: SavedQuery | null) {
  results.canvas.setQuery(query);
}

/**
 * Shows a reopened investigation on the canvas. Its saved query is in the editor and has not run, so the
 * table holds nothing.
 */
export function showInvestigation(results: Results, saved: Json, reopened: Json) {
  const walk = reopened && typeof reopened === "object" && !Array.isArray(reopened) ? reopened.walk : null;
  const graph = walk && typeof walk === "object" && !Array.isArray(walk) ? (walk.graph as unknown as QueryResult["graph"]) : undefined;
  batch(() => {
    results.filter.set("");
    results.sort.set(null);
    results.content.set({ kind: "rows", result: { columns: [], rows: [], cells: [], row_count: 0, truncated: false, elapsed_ms: 0, graph: graph ?? undefined } });
    results.view.set("graph");
  });
  results.canvas.restoreInvestigation(saved, reopened);
}

export function setPlan(results: Results, plan: string) {
  batch(() => {
    results.content.set({ kind: "plan", plan });
    results.view.set("plan");
  });
}

export function setError(results: Results, error: QueryFailure) {
  results.content.set({ kind: "error", error });
}

/** Whether the result holds nodes to draw. */
export function hasGraph(content: Content): boolean {
  return content.kind === "rows" && (content.result.graph?.nodes.length ?? 0) > 0;
}

/**
 * What the tab shows, for `khonsu open --state`: columns, counts and the first 20 rows, the plan, or the
 * error.
 */
export function summary(results: Results): Json {
  const content = results.content();
  switch (content.kind) {
    case "empty":
      return { status: "empty" };
    case "running":
      return { status: "running" };
    case "plan":
      return { status: "plan", plan: content.plan };
    case "error": {
      const { kind, message, line, column } = content.error;
      const error: { [key: string]: Json } = { kind, message };
      if (line !== undefined) error.line = line;
      if (column !== undefined) error.column = column;
      return { status: "error", error };
    }
    case "rows": {
      const result = content.result;
      return {
        status: "rows",
        columns: result.columns,
        row_count: result.row_count,
        truncated: result.truncated,
        rows: result.rows.slice(0, 20),
        graph: result.graph ? { nodes: result.graph.nodes.length, relationships: result.graph.edges.length } : null,
      };
    }
  }
}
