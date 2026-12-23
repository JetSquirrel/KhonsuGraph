/**
 * Path Explorer's state, apart from the canvas that draws it: what to walk, what the last walk found,
 * and the views to go back to.
 *
 * Plain data and plain functions: the canvas (`canvas.ts`) holds one `Explorer`, changes it in its
 * handlers and tells its views. Sentences are given as the key of their text and what fills it
 * (`Line`), so nothing here needs the window's language.
 */
import type { GraphData, GraphEdge, GraphNode, Json } from "../types";

/** The engine's `khonsu_core::explore::DEFAULT_MAX_HOPS`. */
export const DEFAULT_MAX_HOPS = 3;
/** The engine's `khonsu_core::explore::MAX_HOPS`: the most a walk may be asked for. */
export const MAX_HOPS = 16;

/** Along the arrows, against them, or both. */
export type Direction = "out" | "in" | "both";

/** One relationship a walk followed (`khonsu_core::explore::Hop`). */
export interface Hop {
  /** Steps from the nearest start: 1 is a start's own relationship. */
  depth: number;
  from: number;
  to: number;
  edge: number;
  rel_type: string;
  /** True when the walk went along the arrow, false when against it. */
  along: boolean;
}

/** A cap that stopped a walk from showing everything it could reach. */
export type Limit = "hops" | "nodes" | "edges";

/** What a walk found (`khonsu_core::explore::Exploration`). */
export interface Exploration {
  /** The requested starts that are in the graph. */
  starts: number[];
  graph: GraphData;
  /** In the order they were found, nearest first. */
  hops: Hop[];
  depth_reached: number;
  /** Empty means the walk saw everything its filters allow. */
  limits: Limit[];
  cancelled: boolean;
  /** Requested starts that are not in the graph. */
  missing_starts: number[];
}

/** What to walk, as `canvas.explore` takes it. */
export interface WalkRequest {
  starts: number[];
  direction: Direction;
  relTypes: string[];
  maxHops: number;
}

/** One relationship crossed, by its stable reference: how a path is saved. */
export interface HopRef {
  edge: string;
  along: boolean;
}

/** A record, by its stable ID when it has one. */
export interface RecordRef {
  stable_id: string | null;
  internal_id: number;
}

export type GraphState = "unchanged" | "changed" | "not_compared";

/** A `.investigation` file, as far as the canvas reads it (`khonsu_core::investigation::Investigation`). */
export interface SavedInvestigation {
  name: string;
  /** Unix seconds. */
  saved_at: number;
  query?: { language: string; text: string } | null;
  walk?: { direction: Direction; types: string[]; max_hops: number } | null;
}

/** What came back on reopening an investigation (`khonsu_core::investigation::Reopened`). */
export interface Reopened {
  graph_state: GraphState;
  differences: string[];
  missing_seeds: RecordRef[];
  target_missing: boolean;
  unsure: RecordRef[];
  walk: Exploration | null;
  target: number | null;
  path: Json;
  path_same: boolean | null;
  incomplete_sources: string[];
  exact_path?: boolean;
}

/** An analysis's own words and what it declares (`khonsu_plugin_protocol::AnalysisInfo`). */
export interface AnalysisInfo {
  id: string;
  title: string;
  description?: string;
  claim?: string;
  /** The labels of the nodes it can say anything about. */
  subject_labels?: string[];
  verdicts: { id: string; title: string; tone: "attention" | "undecided" | "quiet" }[];
  rules?: { rule_id: string; title: string; statement: string }[];
  /** Its words in other languages: locale, then key. */
  translations?: Record<string, Record<string, string>>;
}

/** An analysis a plugin offers. `key` names it to `canvas.analyze`. */
export interface Offered {
  key: string;
  info: AnalysisInfo;
}

export type ConditionStatus = "met" | "not_met" | "unknown";

/** A value that was supplied, or a plain statement that it was not (`khonsu_core::evidence::Field`). */
export type Field<T> = { status: "known"; value: T } | { status: "unknown" };

export interface Condition {
  id: string;
  statement: string;
  status: ConditionStatus;
  /** What was found, in words. */
  detail: string;
  fields: { record: string; field: string; source_field: string; value: Field<Json> }[];
}

/** A finding of an analysis (`khonsu_core::plugin_analysis::Finding`). */
export interface Finding {
  finding_id: string;
  rule_id: string;
  verdict: string;
  /** The evidence ID of the resource it is about. */
  resource: string;
  resource_name: string;
  conditions: Condition[];
  unknowns: string[];
  assumptions: string[];
  /** The candidate path's evidence; `hops` are its hops in words. */
  path: { hops: string[] } | null;
  path_refs?: HopRef[];
  /** The filters that find the path again. */
  walk: { direction: Direction; types: string[]; max_hops: number } | null;
}

export interface Report {
  complete: boolean;
  findings: Finding[];
}

/** One run of an analysis, as `canvas.analyze` answers. */
export interface AnalysisRun {
  report: Report;
  /** Each finding's candidate path as a walk, by finding ID, for those that have one. */
  walks: Record<string, Exploration>;
}

/** A sentence: the key of its text and what fills its `{}`, or `text` as it is. */
export interface Line {
  key?: string;
  args?: string[];
  text?: string;
  /** Says something limited or changed the answer. */
  warn: boolean;
}

/** A canvas to return to. Positions are not kept: the layout starts over. */
export interface View {
  nodes: GraphNode[];
  edges: GraphEdge[];
  walk: Exploration | null;
  selected: number | null;
}

/**
 * What a reopened investigation said, kept beside the walk it gave until the canvas gets another
 * result.
 */
export interface Restored {
  name: string;
  savedAt: number;
  graphState: GraphState;
  differences: string[];
  missingSeeds: RecordRef[];
  targetMissing: boolean;
  unsure: RecordRef[];
  pathSame: boolean | null;
  incompleteSources: string[];
}

export function restoredFrom(saved: SavedInvestigation, reopened: Reopened): Restored {
  return {
    name: saved.name,
    savedAt: saved.saved_at,
    graphState: reopened.graph_state,
    differences: [...(reopened.differences ?? [])],
    missingSeeds: [...(reopened.missing_seeds ?? [])],
    targetMissing: reopened.target_missing ?? false,
    unsure: [...(reopened.unsure ?? [])],
    pathSame: reopened.path_same ?? null,
    incompleteSources: [...(reopened.incomplete_sources ?? [])],
  };
}

/**
 * Everything that differs from when it was saved, as warnings, so that a new answer does not pass for
 * the saved one.
 */
export function restoredLines(restored: Restored): Line[] {
  const name = (record: RecordRef) => record.stable_id ?? `#${record.internal_id}`;
  const names = (records: RecordRef[]) => records.map(name).join(", ");
  const lines: Line[] = [];
  if (restored.graphState === "changed") lines.push({ key: "investigation.changed", warn: true });
  if (restored.graphState === "not_compared") lines.push({ key: "investigation.not_compared", warn: true });
  for (const text of restored.differences) lines.push({ text, warn: true });
  for (const text of restored.incompleteSources) lines.push({ text, warn: true });
  if (restored.missingSeeds.length > 0) lines.push({ key: "investigation.missing_seeds", args: [names(restored.missingSeeds)], warn: true });
  if (restored.targetMissing) {
    lines.push({ key: "investigation.target_missing", warn: true });
  } else if (restored.pathSame === false) {
    lines.push({ key: "investigation.path_differs", warn: true });
  }
  if (restored.unsure.length > 0) lines.push({ key: "investigation.unsure", args: [names(restored.unsure)], warn: true });
  lines.push({ key: "investigation.reopened", args: [restored.name, formatUnixTime(restored.savedAt)], warn: false });
  return lines;
}

/** At most this many views are kept; the oldest goes first. */
export const HISTORY = 20;

export class Explorer {
  direction: Direction = "out";
  /** Sorted. Empty follows every type. */
  types: string[] = [];
  maxHops = DEFAULT_MAX_HOPS;
  /** Added starts, sorted; with none, a walk starts from the selected node. */
  starts: number[] = [];
  /** Relationship types in the graph, to offer as filters. */
  available: string[] = [];
  /** The token of the walk that is running; `canvas.cancel` with it stops the walk at its next query. */
  running: string | null = null;
  walk: Exploration | null = null;
  /** A walk that failed; the canvas keeps what it had. */
  error: string | null = null;
  /** Analyses that plugins offer, and which apply is up to their labels. */
  analyses: Offered[] = [];
  /** The last run of each analysis by its key, kept until the canvas gets a new result. */
  reports = new Map<string, AnalysisRun>();
  /** Those running, each with the token that stops it. */
  checking = new Map<string, string>();
  analysisErrors = new Map<string, string>();
  /** The reopened investigation this walk came from. */
  restored: Restored | null = null;
  /** The finding path on the canvas, as hops and as what to save for it. */
  findingPath: { hops: Hop[]; refs: HopRef[] } | null = null;
  private history: View[] = [];

  /** What to walk from `selected`, unless no node was chosen. */
  request(selected: number | null): WalkRequest | null {
    if (this.starts.length === 0 && selected === null) return null;
    return {
      starts: this.starts.length === 0 ? [selected as number] : [...this.starts],
      direction: this.direction,
      relTypes: [...this.types],
      maxHops: this.maxHops,
    };
  }

  changeHops(by: number) {
    this.maxHops = clampHops(this.maxHops + by);
  }

  toggleType(name: string) {
    this.types = this.types.includes(name) ? this.types.filter((t) => t !== name) : [...this.types, name].sort();
  }

  toggleStart(id: number) {
    this.starts = this.starts.includes(id) ? this.starts.filter((s) => s !== id) : [...this.starts, id].sort((a, b) => a - b);
  }

  pushView(view: View) {
    if (this.history.length === HISTORY) this.history.shift();
    this.history.push(view);
  }

  popView(): View | null {
    return this.history.pop() ?? null;
  }

  canGoBack(): boolean {
    return this.history.length > 0;
  }

  /**
   * A new result on the canvas: nothing here describes it any more. Filters stay, since they are what
   * the person is looking for. Returns the tokens of the analyses that were running, for the caller to
   * stop: what they would report no longer describes the canvas.
   */
  forgetWalks(): string[] {
    this.walk = null;
    this.error = null;
    this.reports.clear();
    this.analysisErrors.clear();
    const stopped = [...this.checking.values()];
    this.checking.clear();
    this.restored = null;
    this.findingPath = null;
    this.starts = [];
    this.history = [];
    return stopped;
  }

  /**
   * The warnings about the last walk, for the canvas to show when no node is selected and the panel is
   * out of sight.
   */
  warnings(): Line[] {
    return this.statusLines().filter((line) => line.warn);
  }

  /**
   * Says what the last walk found and everything that limited it. These sentences are what stops an
   * empty answer reading as "nothing is there".
   */
  statusLines(): Line[] {
    const lines: Line[] = [];
    if (this.restored) lines.push(...restoredLines(this.restored));
    if (this.error !== null) lines.push({ key: "explore.failed", args: [this.error], warn: true });
    const walk = this.walk;
    if (!walk) return lines;
    if (walk.hops.length === 0 && isComplete(walk)) {
      lines.push({ key: "explore.none", warn: false });
    } else {
      lines.push({
        key: "explore.found",
        args: [String(walk.graph.nodes.length), String(walk.graph.edges.length), String(walk.depth_reached)],
        warn: false,
      });
    }
    for (const limit of walk.limits) lines.push({ key: `explore.limit.${limit}`, warn: true });
    if (walk.cancelled) lines.push({ key: "explore.cancelled", warn: true });
    if (walk.missing_starts.length > 0) lines.push({ key: "explore.missing_start", warn: true });
    return lines;
  }

  /**
   * What to save as the exact path when saving at `node`: the finding path, if the walk is still that
   * path and `node` is where it ends.
   */
  exactPathTo(node: number): HopRef[] {
    const saved = this.findingPath;
    if (!saved || !this.walk || !sameHops(this.walk.hops, saved.hops)) return [];
    const last = saved.hops[saved.hops.length - 1];
    return last !== undefined && last.to === node ? [...saved.refs] : [];
  }
}

/** Hops kept between 1 and the engine's most. */
export function clampHops(hops: number): number {
  return Math.min(MAX_HOPS, Math.max(1, Math.trunc(hops)));
}

/**
 * Whether the result is everything the filters allow. An incomplete walk that found nothing has not
 * shown that nothing is there.
 */
export function isComplete(walk: Exploration): boolean {
  return walk.limits.length === 0 && !walk.cancelled;
}

export function sameHops(a: readonly Hop[], b: readonly Hop[]): boolean {
  return (
    a.length === b.length &&
    a.every((hop, i) => {
      const other = b[i];
      return (
        hop.depth === other.depth && hop.from === other.from && hop.to === other.to && hop.edge === other.edge && hop.rel_type === other.rel_type && hop.along === other.along
      );
    })
  );
}

/** Whether this analysis can say anything about a node with these labels. */
export function appliesTo(offered: Offered, labels: readonly string[]): boolean {
  const subjects = offered.info.subject_labels ?? [];
  return labels.some((label) => subjects.includes(label));
}

/** The findings about the record with evidence ID `resource`, in the report's order. */
export function findingsFor(report: Report, resource: string): Finding[] {
  return report.findings.filter((finding) => finding.resource === resource);
}

/** A plugin's text in the language `locale`, falling back on what it wrote. */
export function analysisText(info: AnalysisInfo, locale: string, key: string, fallback: string): string {
  const table = info.translations?.[locale];
  const text = table && Object.prototype.hasOwnProperty.call(table, key) ? table[key] : undefined;
  return typeof text === "string" ? text : fallback;
}

/** A verdict's words, from the analysis that gave it. */
export function verdictText(info: AnalysisInfo, locale: string, id: string): string {
  const title = info.verdicts.find((verdict) => verdict.id === id)?.title ?? id;
  return analysisText(info, locale, `verdict.${id}`, title);
}

/** A rule's title, from the analysis that has it. */
export function ruleText(info: AnalysisInfo, locale: string, id: string): string {
  const title = (info.rules ?? []).find((rule) => rule.rule_id === id)?.title ?? id;
  return analysisText(info, locale, `rule.${id}`, title);
}

export function statusKey(status: ConditionStatus): string {
  switch (status) {
    case "met":
      return "analysis.status.met";
    case "not_met":
      return "analysis.status.not_met";
    default:
      return "analysis.status.unknown";
  }
}

/** Unix seconds as `2026-10-15 00:00:00 UTC`, as `khonsu_core::util::format_unix_time` writes them. */
export function formatUnixTime(secs: number): string {
  const iso = new Date(secs * 1000).toISOString();
  return `${iso.slice(0, 10)} ${iso.slice(11, 19)} UTC`;
}
