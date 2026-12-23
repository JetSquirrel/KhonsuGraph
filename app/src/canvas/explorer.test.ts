import { expect, test } from "nsh/test";
import type { GraphEdge, GraphNode } from "../types";
import {
  analysisText,
  appliesTo,
  DEFAULT_MAX_HOPS,
  Explorer,
  findingsFor,
  formatUnixTime,
  HISTORY,
  MAX_HOPS,
  restoredFrom,
  restoredLines,
  ruleText,
  statusKey,
  verdictText,
  type AnalysisRun,
  type Exploration,
  type Finding,
  type Hop,
  type Line,
  type Offered,
  type Restored,
  type View,
} from "./explorer";

const node = (id: number, name: string): GraphNode => ({ id, labels: ["N"], properties: { name } });
const edge = (id: number, source: number, target: number): GraphEdge => ({ id, source, target, rel_type: "NEXT", properties: {} });
const hop = (depth: number, from: number, to: number, edge: number): Hop => ({ depth, from, to, edge, rel_type: "NEXT", along: true });

const empty = (): Exploration => ({ starts: [], graph: { nodes: [], edges: [] }, hops: [], depth_reached: 0, limits: [], cancelled: false, missing_starts: [] });

/** `a → b → c`, and `a → d` off to the side. */
const walk = (): Exploration => ({
  ...empty(),
  starts: [1],
  graph: { nodes: [node(1, "a"), node(2, "b"), node(3, "c"), node(4, "d")], edges: [edge(10, 1, 2), edge(11, 2, 3), edge(12, 1, 4)] },
  hops: [hop(1, 1, 2, 10), hop(1, 1, 4, 12), hop(2, 2, 3, 11)],
  depth_reached: 2,
});

const offered = (): Offered => ({
  key: "demo/links",
  info: {
    id: "links",
    title: "Links",
    subject_labels: ["Thing"],
    verdicts: [{ id: "flagged", title: "Flagged", tone: "attention" }],
    rules: [{ rule_id: "demo.rule", title: "A rule", statement: "It holds." }],
    translations: { zh: { "verdict.flagged": "已标记" } },
  },
});

const finding = (): Finding => ({
  finding_id: "f",
  rule_id: "demo.rule",
  verdict: "flagged",
  resource: "node:db",
  resource_name: "db",
  conditions: [],
  unknowns: [],
  assumptions: [],
  path: null,
  walk: null,
});

const run = (): AnalysisRun => ({ report: { complete: true, findings: [finding()] }, walks: {} });

const restored = (over: Partial<Restored> = {}): Restored => ({
  name: "web tier",
  savedAt: 1000,
  graphState: "unchanged",
  differences: [],
  missingSeeds: [],
  targetMissing: false,
  unsure: [],
  pathSame: true,
  incompleteSources: [],
  ...over,
});

const keys = (lines: Line[]) => lines.map((line) => line.key ?? line.text);
const warned = (lines: Line[], what: string) => lines.some((line) => line.warn && (line.key === what || line.text === what || (line.args ?? []).some((arg) => arg.includes(what))));

test("canvas explorer: a plugin's words are used with its own as the fallback", () => {
  const info = offered().info;
  expect(analysisText(info, "en", "no.such.key", "fallback")).toBe("fallback");
  expect(ruleText(info, "en", "demo.rule")).toBe("A rule");
  // An ID is better than nothing.
  expect(ruleText(info, "en", "unheard.of")).toBe("unheard.of");
  expect(verdictText(info, "en", "unheard_of")).toBe("unheard_of");
  expect(verdictText(info, "en", "flagged")).toBe("Flagged");
  expect(verdictText(info, "zh", "flagged")).toBe("已标记");
  expect(analysisText(info, "en", "constructor", "fallback")).toBe("fallback");
  expect(["met", "not_met", "unknown"].map((status) => statusKey(status as "met"))).toEqual(["analysis.status.met", "analysis.status.not_met", "analysis.status.unknown"]);
});

test("canvas explorer: an analysis is offered on the labels it declares", () => {
  expect(appliesTo(offered(), ["Thing"])).toBe(true);
  expect(appliesTo(offered(), ["Other", "Thing"])).toBe(true);
  expect(appliesTo(offered(), ["Instance"])).toBe(false);
  expect(appliesTo({ key: "k", info: { id: "x", title: "X", verdicts: [] } }, ["Thing"])).toBe(false);
});

test("canvas explorer: findings are matched to the selected node and a new result drops them", () => {
  expect(findingsFor(run().report, "node:db").length).toBe(1);
  expect(findingsFor(run().report, "node-internal:99")).toEqual([]);

  const explorer = new Explorer();
  explorer.reports.set("demo/links", run());
  explorer.analysisErrors.set("demo/links", "x");
  explorer.checking.set("demo/links", "token-1");
  explorer.analyses = [offered()];
  const stopped = explorer.forgetWalks();
  // The graph may have changed, and what is running is to be stopped.
  expect(explorer.reports.size).toBe(0);
  expect(explorer.analysisErrors.size).toBe(0);
  expect(explorer.checking.size).toBe(0);
  expect(stopped).toEqual(["token-1"]);
  // What plugins offer has not changed.
  expect(explorer.analyses.length).toBe(1);
});

test("canvas explorer: a reopened investigation says nothing alarming when nothing changed", () => {
  const lines = restoredLines(restored());
  expect(lines.length).toBe(1);
  expect(lines[0]).toEqual({ key: "investigation.reopened", args: ["web tier", "1970-01-01 00:16:40 UTC"], warn: false });
});

test("canvas explorer: every difference from when it was saved is a warning", () => {
  const record = (id: string) => ({ stable_id: id, internal_id: 1 });
  const lines = restoredLines(
    restored({
      graphState: "changed",
      differences: ["Nodes: 1 when saved, 2 now."],
      missingSeeds: [record("shop/gone")],
      unsure: [{ stable_id: null, internal_id: 7 }],
      pathSame: false,
    }),
  );
  expect(warned(lines, "investigation.changed")).toBe(true);
  expect(warned(lines, "Nodes: 1 when saved, 2 now.")).toBe(true);
  expect(warned(lines, "shop/gone")).toBe(true);
  expect(warned(lines, "#7")).toBe(true);
  expect(warned(lines, "investigation.path_differs")).toBe(true);

  // The target having gone says more than the path differing.
  const gone = restoredLines(restored({ targetMissing: true, pathSame: false }));
  expect(warned(gone, "investigation.target_missing")).toBe(true);
  expect(keys(gone)).not.toContain("investigation.path_differs");

  // Too large to compare is not the same as unchanged.
  expect(restoredLines(restored({ graphState: "not_compared" }))[0]).toEqual({ key: "investigation.not_compared", warn: true });
});

test("canvas explorer: what a reopened investigation said is read from the file and the answer", () => {
  const from = restoredFrom(
    { name: "web tier", saved_at: 1000 },
    { graph_state: "changed", differences: ["d"], missing_seeds: [], target_missing: true, unsure: [], walk: null, target: null, path: null, path_same: null, incomplete_sources: ["s"] },
  );
  expect(from).toEqual(restored({ graphState: "changed", differences: ["d"], targetMissing: true, pathSame: null, incompleteSources: ["s"] }));
});

test("canvas explorer: the warnings of a reopened investigation reach the canvas and a new result clears them", () => {
  const explorer = new Explorer();
  explorer.restored = restored({ graphState: "changed" });
  expect(keys(explorer.warnings())).toEqual(["investigation.changed"]);

  // With no node selected this is all that shows, so a lost path must be in it.
  explorer.restored = restored({ graphState: "changed", pathSame: false });
  expect(keys(explorer.warnings())).toContain("investigation.path_differs");

  explorer.forgetWalks();
  expect(explorer.restored).toBe(null);
  expect(explorer.warnings()).toEqual([]);
});

// Saving a finding's path keeps that path, not the fewest hops a walk would find. Once the walk or the
// selection moves on it is a normal save.
test("canvas explorer: only the finding path still on the canvas is saved exactly", () => {
  const hops = [hop(1, 1, 2, 10), hop(2, 2, 3, 11)];
  const refs = [
    { edge: "rel:ab", along: true },
    { edge: "rel:bc", along: true },
  ];
  const explorer = new Explorer();
  explorer.walk = { ...empty(), hops: hops.map((h) => ({ ...h })) };
  explorer.findingPath = { hops, refs };
  expect(explorer.exactPathTo(3)).toEqual(refs);
  // Another node on it means the path to that node.
  expect(explorer.exactPathTo(2)).toEqual([]);
  // Another walk replaced it.
  explorer.walk = walk();
  expect(explorer.exactPathTo(3)).toEqual([]);
  explorer.forgetWalks();
  expect(explorer.findingPath).toBe(null);
});

test("canvas explorer: a walk starts from the selection unless starts were added", () => {
  const explorer = new Explorer();
  expect(explorer.request(null)).toBe(null);
  expect(explorer.request(7)?.starts).toEqual([7]);

  explorer.toggleStart(2);
  explorer.toggleStart(1);
  expect(explorer.request(7)?.starts).toEqual([1, 2]);
  expect(explorer.request(null)?.starts).toEqual([1, 2]);

  explorer.toggleStart(1);
  expect(explorer.request(null)?.starts).toEqual([2]);
});

test("canvas explorer: the request carries the filters and hops stay in range", () => {
  const explorer = new Explorer();
  expect(explorer.maxHops).toBe(DEFAULT_MAX_HOPS);
  explorer.direction = "in";
  explorer.toggleType("CALLS");
  explorer.toggleType("RUNS");
  explorer.toggleType("RUNS");
  for (let i = 0; i < 40; i++) explorer.changeHops(1);
  expect(explorer.maxHops).toBe(MAX_HOPS);
  for (let i = 0; i < 40; i++) explorer.changeHops(-1);
  expect(explorer.maxHops).toBe(1);

  expect(explorer.request(1)).toEqual({ starts: [1], direction: "in", relTypes: ["CALLS"], maxHops: 1 });
});

test("canvas explorer: going back returns views newest first and keeps a bounded number", () => {
  const explorer = new Explorer();
  expect(explorer.canGoBack()).toBe(false);
  const view = (id: number): View => ({ nodes: [node(id, "x")], edges: [], walk: null, selected: null });
  for (let id = 0; id < HISTORY + 5; id++) explorer.pushView(view(id));
  expect(explorer.popView()?.nodes[0].id).toBe(HISTORY + 4);
  let remaining = 1;
  let oldest: number | null = null;
  for (let next = explorer.popView(); next; next = explorer.popView()) {
    remaining += 1;
    oldest = next.nodes[0].id;
  }
  expect(remaining).toBe(HISTORY);
  expect(oldest).toBe(5);
});

test("canvas explorer: a new result forgets walks but keeps the filters", () => {
  const explorer = new Explorer();
  explorer.walk = walk();
  explorer.error = "x";
  explorer.maxHops = 5;
  explorer.toggleStart(1);
  explorer.toggleType("CALLS");
  explorer.pushView({ nodes: [], edges: [], walk: null, selected: null });
  explorer.forgetWalks();
  expect(explorer.walk).toBe(null);
  expect(explorer.error).toBe(null);
  expect(explorer.starts).toEqual([]);
  expect(explorer.canGoBack()).toBe(false);
  expect(explorer.maxHops).toBe(5);
  expect(explorer.types).toEqual(["CALLS"]);
});

test("canvas explorer: an empty or cut answer says which it is", () => {
  const lines = (found: Exploration, error: string | null = null) => {
    const explorer = new Explorer();
    explorer.walk = found;
    explorer.error = error;
    return explorer.statusLines();
  };
  expect(lines(empty())).toEqual([{ key: "explore.none", warn: false }]);

  // Empty because it was stopped is a warning, not "no relationships".
  const cancelled = lines({ ...empty(), cancelled: true });
  expect(keys(cancelled)).not.toContain("explore.none");
  expect(cancelled).toContainEqual({ key: "explore.cancelled", warn: true });

  const capped = lines({ ...walk(), limits: ["hops", "nodes", "edges"] });
  expect(capped[0]).toEqual({ key: "explore.found", args: ["4", "3", "2"], warn: false });
  for (const key of ["explore.limit.hops", "explore.limit.nodes", "explore.limit.edges"]) expect(capped).toContainEqual({ key, warn: true });

  expect(lines({ ...empty(), missing_starts: [9] })).toContainEqual({ key: "explore.missing_start", warn: true });

  expect(lines(empty(), "boom")[0]).toEqual({ key: "explore.failed", args: ["boom"], warn: true });
});

test("canvas explorer: only an incomplete walk warns on the canvas", () => {
  const explorer = new Explorer();
  expect(explorer.warnings()).toEqual([]);
  explorer.walk = walk();
  expect(explorer.warnings()).toEqual([]);
  explorer.walk = { ...walk(), limits: ["hops"] };
  expect(keys(explorer.warnings())).toEqual(["explore.limit.hops"]);
});

test("canvas explorer: a time is written as the engine writes it", () => {
  expect(formatUnixTime(0)).toBe("1970-01-01 00:00:00 UTC");
  expect(formatUnixTime(1_792_022_400)).toBe("2026-10-15 00:00:00 UTC");
});
