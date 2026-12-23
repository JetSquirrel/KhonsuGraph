/**
 * A graph canvas's state and what acts on it: the nodes and relationships it holds, the selection, the
 * looks a page gives it, Path Explorer's walks, investigations and plugin analyses.
 *
 * The state lives here, not in the view (`index.tsx`), so a canvas whose view is hidden or drawn
 * somewhere else comes back as it was: same nodes, same places, same selection, same way back.
 * Layout, painting and interaction are nsh-graph's; this owns the HawDB side.
 */
import { Clipboard, signal, token, type Signal } from "nsh";
import { FileDialog } from "nsh/desktop";
import { createGraphController, type GraphController, type GraphData as DrawnData, type LabelMode, type Selection } from "nsh-graph";
import { homedir } from "os";
import { trf } from "../i18n";
import { call, callSync } from "../native";
import { toast, toastError } from "../store/app";
import type { GraphData, GraphEdge, GraphNode, GraphSchema, Json, SavedQuery } from "../types";
import {
  clampHops,
  Explorer,
  restoredFrom,
  sameHops,
  type AnalysisRun,
  type Direction,
  type Exploration,
  type Offered,
  type Reopened,
  type SavedInvestigation,
  type View,
} from "./explorer";
import { danglingEndpoints, edgeId, firstLabel, groupValue, hexColor, number, toEdge, toNode, type Colors, type Look, type NodeStyle } from "./nodes";
import * as palette from "./palette";

/** Above this many nodes the canvas shows the first ones and says so. */
export const NODE_LIMIT = 2000;

/** The file extension of a saved investigation (`khonsu_core::investigation::EXTENSION`). */
const INVESTIGATION_EXTENSION = "investigation";

export type CanvasEvent =
  /**
   * The person selected a node (or with `null`, cleared the selection or picked a relationship).
   * `record` is the node, for a page filter to pick its property.
   */
  | { kind: "select"; node: number | null; record?: GraphNode }
  /** The canvas now fills the window, or is back in its place. The canvas does this itself; nothing is asked of its owner. */
  | { kind: "maximize"; on: boolean };

export type Selected = { kind: "node"; id: number } | { kind: "edge"; id: number };

/** A value the inspector shows: a text of the window's own by its key, then `text` as it is. */
export interface Words {
  key: string | null;
  text: string;
}

/** What `canvas.inspect` says about the selection. */
export interface Inspected {
  /** The selection this is about; what is shown for another is out of date. */
  of: Selected;
  /** The record's properties as they may be shown, possible secrets masked. */
  properties: Record<string, Json>;
  evidence: {
    /** The evidence ID: what a plugin's finding names its resource by. */
    id: string;
    rows: [string, Words][];
    stable: boolean;
    redacted: string[];
    /** The whole record as JSON, to copy. */
    copy: string;
  };
  /** The hops the last walk took to the node, in words. */
  path: string[];
  /** That path's evidence as JSON, to copy. */
  pathCopy: string | null;
}

/** One line of the legend: what a color means and how many nodes have it. */
export interface LegendEntry {
  label: string;
  /** Set when the label is "No <property>": the property that has no value. */
  none?: string;
  color: string;
  count: number;
}

/** The colors nodes are drawn in: the palette and the theme. */
const COLORS: Colors = {
  slot: (slot) => palette.color(slot),
  label: (label) => palette.labelColor(label),
  named: (name) => (name === "muted" ? token("muted-foreground") : (hexColor(name) ?? palette.tone(name)?.rule ?? null)),
  muted: () => token("muted-foreground"),
};

let nextToken = 1;
/** A name for one walk or analysis run, to stop it by. */
const runToken = () => `canvas-${Date.now()}-${nextToken++}`;

function stop(token: string) {
  try {
    callSync("canvas.cancel", { token });
  } catch (error) {
    console.warn("the run was not stopped:", error);
  }
}

const sameSelected = (a: Selected | null, b: Selected | null) => a === b || (a !== null && b !== null && a.kind === b.kind && a.id === b.id);

export class GraphCanvasModel {
  /** nsh-graph's handle on the view that draws this canvas, while one does. */
  readonly controller: GraphController = createGraphController();
  /** Everything on the canvas, by HawDB id, for the inspector. */
  private readonly nodes = new Map<number, GraphNode>();
  private readonly edges = new Map<number, GraphEdge>();
  readonly explorer = new Explorer();
  /** Bumped whenever the nodes, the relationships, their look or the explorer change: what the views read. */
  private readonly revision = signal(0);
  readonly selected: Signal<Selected | null> = signal<Selected | null>(null, { equals: sameSelected });
  readonly inspected = signal<Inspected | null>(null);
  /** Nodes the result held beyond `NODE_LIMIT`. */
  readonly hidden = signal(0);
  readonly expanding = signal(false);
  /** The canvas shows only one path of the last walk. */
  readonly pathView = signal(false);
  /** The node property nodes are grouped by, if any. */
  readonly groupKey = signal<string | null>(null);
  /** Which captions are drawn: a page `graph`'s `labels`. */
  private readonly labels = signal<string | null>(null);
  /** Whether the pointer is over something on the graph. */
  readonly hovering = signal(false);
  /** Whether a hovered or picked node fades the rest: a page `graph`'s `highlight`. */
  private focusDimming = true;
  /** A page panel shows no inspector: its width is the grid's. */
  readonly compact = signal(false);
  /** Drawn over the whole window below the title bar, instead of in place. */
  readonly maximized = signal(false);
  /** Offers the button that fills the window; a page panel has its own, which enlarges the panel within the page. */
  readonly canFillWindow = signal(true);
  /** The query behind this result, to keep with a saved investigation. */
  private query: SavedQuery | null = null;
  /** The node property shown as each node's caption, before the usual name-like ones: a page `graph`'s `caption`. */
  private captionKey: string | null = null;
  /** A page `graph`'s `color`, `colors` and `size`. */
  private style: NodeStyle = {};
  /** Values of the color property in the order they were first seen; kept while the canvas shows one result. */
  private colorSlots: string[] = [];
  private sizeRange: [number, number] | null = null;
  /** Counts canvas replacements, so a late answer about relationship ends never overwrites a newer canvas. */
  private loadGeneration = 0;
  private inspectGeneration = 0;
  /** Where the nodes were when a view last drew them, for the next view to put them back. */
  private positions = new Map<string, { x: number; y: number }>();
  private readonly listeners = new Set<(event: CanvasEvent) => void>();

  constructor() {
    // nsh-graph has no option against fading, so its engine is told that nothing is in focus. `_attach` is
    // how a `GraphView` hands the engine over; `canvas.test.ts` fails if a new nsh-graph changes either.
    const attach = this.controller._attach.bind(this.controller);
    this.controller._attach = (engine, ...rest) => {
      const focus = engine.focus.bind(engine);
      engine.focus = () => (this.focusDimming ? focus() : null);
      attach(engine, ...rest);
    };
  }

  // ---- What the views read

  /**
   * nsh-graph's captions for `labels`. `focus` is only those around the hovered or picked node: none while
   * there is no such node, and `auto` otherwise, which then captions just those. (With `highlight = "none"`
   * as well nothing is in focus to nsh-graph, and `auto` captions every node big enough.)
   */
  labelMode(): LabelMode {
    switch (this.labels()) {
      case "all":
        return "always";
      case "none":
        return "never";
      case "focus":
        return this.hovering() || this.controller.selection() !== null ? "auto" : "never";
      default:
        return "auto";
    }
  }

  /** Reads the revision: whatever calls it runs again when the canvas changes. */
  private track() {
    this.revision();
  }

  private changed() {
    this.revision.update((n) => n + 1);
  }

  /** The nodes and relationships as nsh-graph draws them, in the colors of the theme as it is now. */
  drawn(): DrawnData<GraphNode, GraphEdge> {
    this.track();
    const look = this.look();
    return {
      nodes: [...this.nodes.values()].map((node) => toNode(node, look, COLORS)),
      edges: [...this.edges.values()].map(toEdge),
    };
  }

  nodeCount(): number {
    this.track();
    return this.nodes.size;
  }

  node(id: number): GraphNode | undefined {
    this.track();
    return this.nodes.get(id);
  }

  edge(id: number): GraphEdge | undefined {
    this.track();
    return this.edges.get(id);
  }

  allNodes(): GraphNode[] {
    this.track();
    return [...this.nodes.values()];
  }

  /** The explorer, read so that the reader follows its changes. */
  explored(): Explorer {
    this.track();
    return this.explorer;
  }

  selectedNode(): number | null {
    const selected = this.selected();
    return selected?.kind === "node" ? selected.id : null;
  }

  /** What `canvas.inspect` said about what is selected now, once it has answered. */
  inspection(): Inspected | null {
    const inspected = this.inspected();
    return inspected && sameSelected(inspected.of, this.selected()) ? inspected : null;
  }

  /** What the colors mean: labels, or the color property's values in slot order. */
  legend(): LegendEntry[] {
    this.track();
    const key = this.style.color ?? null;
    if (key === null) {
      const counts = new Map<string, number>();
      for (const node of this.nodes.values()) {
        const label = firstLabel(node);
        if (label !== "") counts.set(label, (counts.get(label) ?? 0) + 1);
      }
      return [...counts.keys()].sort().map((label) => ({ label, color: palette.labelColor(label), count: counts.get(label) ?? 0 }));
    }
    const look = this.look();
    const counts = new Map<string, number>();
    let none = 0;
    for (const node of this.nodes.values()) {
      const value = groupValue(node, key);
      if (value === null) none += 1;
      else counts.set(value, (counts.get(value) ?? 0) + 1);
    }
    const legend: LegendEntry[] = [];
    for (const value of this.colorSlots) {
      const count = counts.get(value);
      if (count === undefined) continue;
      const probe: GraphNode = { id: 0, labels: [], properties: { [key]: value } };
      legend.push({ label: value, color: toNode(probe, look, COLORS).color ?? COLORS.muted(), count });
    }
    if (none > 0) legend.push({ label: key, none: key, color: COLORS.muted(), count: none });
    return legend;
  }

  private look(): Look {
    return { caption: this.captionKey, group: this.groupKey(), style: this.style, colorSlots: this.colorSlots, sizeRange: this.sizeRange };
  }

  // ---- The contract with the canvas's owner

  /** Show a new result. Relationship ends the result left out are fetched so every edge has both ends on the canvas. */
  setData(data: GraphData) {
    this.loadGeneration += 1;
    const generation = this.loadGeneration;
    this.explorer.forgetWalks().forEach(stop);
    if (!this.compact()) this.discoverAnalyses();
    this.pathView.set(false);
    this.nodes.clear();
    this.edges.clear();
    this.positions.clear();
    this.colorSlots = [];
    this.sizeRange = null;
    this.setSelected(null);
    this.hidden.set(Math.max(0, data.nodes.length - NODE_LIMIT));
    const missing = danglingEndpoints(data.nodes, data.edges);
    const nodes = data.nodes.slice(0, NODE_LIMIT);
    const edges = data.edges;
    if (missing.length === 0 || missing.length > 500 || this.hidden() > 0) {
      this.load(nodes, edges);
      return;
    }
    // The canvas is empty while the missing ends load, so stale nodes of the result before never linger or get clicked.
    this.changed();
    call<GraphData>("canvas.nodes", { ids: missing }).then(
      (extra) => {
        if (this.loadGeneration === generation) this.load([...nodes, ...extra.nodes], edges);
      },
      () => {
        if (this.loadGeneration === generation) this.load(nodes, edges);
      },
    );
  }

  setQuery(query: SavedQuery | null) {
    this.query = query;
  }

  /**
   * Show a reopened investigation: its filters, walk and chosen path, and everything that differs from
   * when it was saved.
   */
  restoreInvestigation(savedJson: Json, reopenedJson: Json) {
    const saved = savedJson as unknown as SavedInvestigation;
    const reopened = reopenedJson as unknown as Reopened;
    const walk = reopened.walk ?? null;
    this.setData(walk?.graph ?? { nodes: [], edges: [] });
    this.query = saved.query ?? null;
    if (saved.walk) {
      this.explorer.direction = saved.walk.direction;
      this.explorer.types = [...new Set(saved.walk.types)].sort();
      this.explorer.maxHops = clampHops(saved.walk.max_hops);
    }
    this.explorer.restored = restoredFrom(saved, reopened);
    this.explorer.walk = walk;
    this.changed();
    this.loadRelationshipTypes();
    if (reopened.exact_path) {
      // The canvas already holds that path and nothing else.
      this.pathView.set(true);
    } else if (reopened.target !== null && reopened.target !== undefined && reopened.path) {
      void this.showPath(reopened.target);
    }
  }

  /** A page `graph`'s `labels` and `highlight` (see `khonsu_page::model::LABELS`); `null` keeps the defaults. */
  setLook(labels: string | null, highlight: string | null) {
    this.labels.set(labels);
    this.focusDimming = highlight !== "none";
  }

  /**
   * For a page panel: no inspector, `captionKey` as the caption and nodes grouped by `groupKey`.
   * Takes effect with the next `setData`.
   */
  configure(captionKey: string | null, groupKey: string | null, compact: boolean) {
    this.captionKey = captionKey;
    this.groupKey.set(groupKey);
    this.style = {};
    this.compact.set(compact);
    this.canFillWindow.set(!compact);
  }

  /** Color and size the nodes by their properties, for a page `graph`. Takes effect with the next `setData`; call after `configure`. */
  setStyle(style: NodeStyle) {
    this.style = style ?? {};
  }

  /** Group the nodes on the canvas by `key`, or stop grouping. The layout starts over, since group members are drawn together. */
  setGroupKey(key: string | null) {
    if (this.groupKey() === key) return;
    this.groupKey.set(key);
    this.controller.clearSelection();
    this.setSelected(null);
    this.changed();
    this.controller.relayout();
  }

  /**
   * Show the inspector beside the canvas, or not, as a page panel does once enlarged; the graph is
   * fitted to the size it is left with.
   */
  setCompact(compact: boolean) {
    if (this.compact() === compact) return;
    this.compact.set(compact);
    if (!compact && this.explorer.analyses.length === 0) this.discoverAnalyses();
    this.fitOnceLaidOut();
  }

  /** What the canvas holds, for `khonsu open --state`. */
  summary(): Json {
    const selected = this.selected();
    return {
      nodes: this.nodes.size,
      edges: this.edges.size,
      hidden: this.hidden(),
      selected: selected ? { kind: selected.kind, id: selected.id } : null,
      group: this.groupKey(),
      path: this.pathView(),
    };
  }

  onEvent(listener: (event: CanvasEvent) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private emit(event: CanvasEvent) {
    for (const listener of this.listeners) {
      try {
        listener(event);
      } catch (error) {
        console.error("a canvas listener failed:", error);
      }
    }
  }

  // ---- Putting records on the canvas

  private load(nodes: GraphNode[], edges: GraphEdge[]) {
    this.admit(nodes, edges);
    this.changed();
  }

  /**
   * Record the nodes and relationships not on the canvas yet. Relationships whose ends are missing are
   * dropped. nsh-graph places each new node next to a neighbor and leaves the others where they are.
   */
  private admit(nodes: GraphNode[], edges: GraphEdge[]) {
    palette.registerLabels(nodes.map(firstLabel).filter((label) => label !== ""));
    this.noteStyled(nodes);
    for (const node of nodes) {
      if (!this.nodes.has(node.id)) this.nodes.set(node.id, node);
    }
    for (const edge of edges) {
      if (this.nodes.has(edge.source) && this.nodes.has(edge.target) && !this.edges.has(edge.id)) this.edges.set(edge.id, edge);
    }
  }

  /** Give new values of the color property their slots, and widen the size range to take in `nodes`. */
  private noteStyled(nodes: GraphNode[]) {
    const colorKey = this.style.color ?? null;
    if (colorKey !== null) {
      for (const node of nodes) {
        const value = groupValue(node, colorKey);
        if (value !== null && !this.colorSlots.includes(value)) this.colorSlots.push(value);
      }
    }
    const sizeKey = this.style.size ?? null;
    if (sizeKey !== null) {
      for (const node of nodes) {
        const value = number(node, sizeKey);
        if (value === null) continue;
        this.sizeRange = this.sizeRange ? [Math.min(this.sizeRange[0], value), Math.max(this.sizeRange[1], value)] : [value, value];
      }
    }
  }

  private replaceCanvas(nodes: GraphNode[], edges: GraphEdge[]) {
    this.loadGeneration += 1;
    this.nodes.clear();
    this.edges.clear();
    this.positions.clear();
    this.setSelected(null);
    this.hidden.set(0);
    this.load(nodes, edges);
    // Positions are not kept: the layout starts over, and fits what is there now.
    this.controller.relayout();
  }

  // ---- Selection

  /** What nsh-graph says is selected: a node, a relationship (the first of a bundle), or nothing. */
  onSelection(selection: Selection<GraphNode, GraphEdge>) {
    let next: Selected | null = null;
    if (selection?.kind === "node") {
      const id = Number(selection.node.id);
      if (this.nodes.has(id)) next = { kind: "node", id };
    } else if (selection?.kind === "edge") {
      const id = edgeId(selection.edge);
      if (id !== null) next = { kind: "edge", id };
    } else if (selection?.kind === "bundle") {
      const id = selection.edges.length > 0 ? edgeId(selection.edges[0]) : null;
      if (id !== null) next = { kind: "edge", id };
    }
    this.setSelected(next);
  }

  private setSelected(next: Selected | null) {
    if (sameSelected(this.selected(), next)) return;
    this.selected.set(next);
    if (next?.kind === "node") {
      this.emit({ kind: "select", node: next.id, record: this.nodes.get(next.id) });
      this.loadRelationshipTypes();
    } else {
      this.emit({ kind: "select", node: null });
    }
    this.refreshInspection();
  }

  /** Select a node as a click on it would (`null` clears), whether or not a view is drawing the canvas. */
  selectNode(id: number | null) {
    // The view first: it lets go of what a data change took away before it takes the new selection.
    if (id === null) this.controller.clearSelection();
    else this.controller.select(String(id));
    this.setSelected(id === null || !this.nodes.has(id) ? null : { kind: "node", id });
  }

  /** Select a relationship as a click on it would. */
  selectEdge(id: number) {
    this.controller.selectEdge(String(id));
    if (this.edges.has(id)) this.setSelected({ kind: "edge", id });
  }

  /** Ask Rust about the selection again: its evidence, its masked properties, the walk's path to it. */
  private refreshInspection() {
    const generation = ++this.inspectGeneration;
    const selected = this.selected();
    if (!selected) {
      this.inspected.set(null);
      return;
    }
    let args: object;
    if (selected.kind === "node") {
      const node = this.nodes.get(selected.id);
      if (!node) return;
      args = { node, walk: this.explorer.walk };
    } else {
      const edge = this.edges.get(selected.id);
      if (!edge) return;
      args = { edge, ends: [edge.source, edge.target].map((id) => this.nodes.get(id)).filter((node) => node !== undefined) };
    }
    call<Omit<Inspected, "of">>("canvas.inspect", args).then(
      (answer) => {
        if (this.inspectGeneration === generation) this.inspected.set({ ...answer, of: selected });
      },
      (error) => console.warn("the selection could not be inspected:", error),
    );
  }

  // ---- The view: where nodes are, how much room there is

  /** Remember where the nodes are, for a view mounted later to put them back. */
  rememberPositions() {
    if (!this.controller.attached) return;
    const positions = new Map<string, { x: number; y: number }>();
    for (const id of this.nodes.keys()) {
      const at = this.controller.position(String(id));
      if (at && Number.isFinite(at.x) && Number.isFinite(at.y)) positions.set(String(id), { x: at.x, y: at.y });
    }
    if (positions.size > 0) this.positions = positions;
  }

  /** A view has just started drawing this canvas: put the nodes and the selection back as they were. */
  restoreView() {
    if (!this.controller.attached) return;
    if (this.positions.size > 0) {
      this.controller.setPositions([...this.positions].map(([id, at]) => ({ id, x: at.x, y: at.y })));
      this.controller.fit();
    }
    const selected = this.selected();
    if (selected?.kind === "node") this.controller.select(String(selected.id));
    else if (selected?.kind === "edge") this.controller.selectEdge(String(selected.id));
  }

  /** Fit the graph to the canvas once a change of size has been laid out. */
  fitOnceLaidOut() {
    requestAnimationFrame(() => requestAnimationFrame(() => this.controller.fit()));
  }

  /** Show the canvas over the whole window, or back in its place, and fit the graph to its new size. */
  toggleMaximized() {
    this.rememberPositions();
    const on = !this.maximized();
    this.maximized.set(on);
    this.emit({ kind: "maximize", on });
    this.fitOnceLaidOut();
  }

  // ---- Neighbors

  /** Add `id`'s neighbors around it. */
  expand(id: number) {
    if (this.expanding()) return;
    this.expanding.set(true);
    call<GraphData>("canvas.neighbors", { id }).then(
      (data) => {
        this.expanding.set(false);
        const fresh = data.nodes.filter((node) => !this.nodes.has(node.id)).length;
        if (this.nodes.size + fresh > NODE_LIMIT) {
          toast(trf("canvas.limit", NODE_LIMIT), { kind: "warning" });
          return;
        }
        this.load(data.nodes, data.edges);
      },
      (error) => {
        this.expanding.set(false);
        toastError(messageOf(error));
      },
    );
  }

  /** Offer the graph's relationship types as filters, once a node is picked. */
  private loadRelationshipTypes() {
    if (this.compact() || this.explorer.available.length > 0) return;
    call<GraphSchema>("graph.schema").then(
      (schema) => {
        this.explorer.available = schema.relationship_types.map((rel) => rel.name);
        this.changed();
      },
      () => {},
    );
  }

  // ---- Path Explorer's filters

  setDirection(direction: Direction) {
    this.explorer.direction = direction;
    this.changed();
  }

  changeHops(by: number) {
    this.explorer.changeHops(by);
    this.changed();
  }

  toggleType(name: string) {
    this.explorer.toggleType(name);
    this.changed();
  }

  toggleStart(id: number) {
    this.explorer.toggleStart(id);
    this.changed();
  }

  // ---- Walks, paths and investigations

  /** By ID, so that a view comes back in the order it would have anyway. */
  private view(): View {
    return {
      nodes: [...this.nodes.values()].sort((a, b) => a.id - b.id),
      edges: [...this.edges.values()].sort((a, b) => a.id - b.id),
      walk: this.explorer.walk,
      selected: this.selectedNode(),
    };
  }

  /**
   * Walk from the chosen starts and add what it finds to the canvas. A walk that would not fit adds
   * nothing and says so, as expanding does.
   */
  explore() {
    if (this.explorer.running !== null) return;
    const request = this.explorer.request(this.selectedNode());
    if (!request) return;
    const running = runToken();
    this.explorer.running = running;
    this.explorer.error = null;
    this.changed();
    call<Exploration>("canvas.explore", { ...request, token: running }).then(
      (walk) => {
        this.explorer.running = null;
        this.showWalk(walk);
        this.changed();
      },
      (error) => {
        this.explorer.running = null;
        this.explorer.error = messageOf(error);
        this.changed();
      },
    );
  }

  /** Stop the walk that is running, at its next query. */
  cancelExplore() {
    if (this.explorer.running !== null) stop(this.explorer.running);
  }

  private showWalk(walk: Exploration) {
    const fresh = walk.graph.nodes.filter((node) => !this.nodes.has(node.id)).length;
    if (this.nodes.size + fresh > NODE_LIMIT) {
      toast(trf("canvas.limit", NODE_LIMIT), { kind: "warning" });
      return;
    }
    this.explorer.pushView(this.view());
    this.pathView.set(false);
    this.admit(walk.graph.nodes, walk.graph.edges);
    this.explorer.walk = walk;
    this.changed();
    // The path to the selected node is the new walk's.
    this.refreshInspection();
  }

  /** Save the walk, filters and chosen path to a file the person picks. The graph is not touched. */
  async saveInvestigation(node: number) {
    if (!this.explorer.request(node)) return;
    let path: string | null;
    try {
      path = await FileDialog.saveFile({
        fileName: `investigation.${INVESTIGATION_EXTENSION}`,
        directory: homedir() || null,
        filters: [{ name: "KhonsuGraph investigation", extensions: [INVESTIGATION_EXTENSION] }],
      });
    } catch (error) {
      toastError(trf("investigation.save_failed", messageOf(error)));
      return;
    }
    if (path !== null) await this.saveInvestigationTo(node, path);
  }

  /** Save the investigation chosen at `node` to `path`, replacing a file there. */
  async saveInvestigationTo(node: number, path: string) {
    const request = this.explorer.request(node);
    if (!request) return;
    // After a walk, its starts and the path to this node are what is on screen; the selection only says which path.
    const walk = this.explorer.walk;
    const inspected = this.inspection();
    const reached = walk !== null && inspected?.of.kind === "node" && inspected.of.id === node && inspected.path.length > 0;
    if (walk && walk.starts.length > 0) request.starts = [...walk.starts];
    try {
      await call("canvas.saveInvestigation", {
        path,
        query: this.query,
        walk: request,
        target: reached ? node : null,
        pathRefs: this.explorer.exactPathTo(node),
      });
      toast(trf("investigation.saved", path), { kind: "success" });
    } catch (error) {
      toastError(trf("investigation.save_failed", messageOf(error)));
    }
  }

  /** Ask the plugins what they offer. Rust keeps the answer while the approved plugins stay the same. */
  private discoverAnalyses() {
    call<Offered[]>("canvas.analyses").then(
      (analyses) => {
        this.explorer.analyses = analyses;
        this.changed();
      },
      (error) => console.warn("the plugins' analyses could not be listed:", error),
    );
  }

  /** Run an analysis over the whole graph, not just the canvas, or stop it if it is running. */
  checkAnalysis(offered: Offered) {
    const key = offered.key;
    const running = this.explorer.checking.get(key);
    if (running !== undefined) {
      this.explorer.checking.delete(key);
      stop(running);
      this.changed();
      return;
    }
    const token = runToken();
    this.explorer.checking.set(key, token);
    this.explorer.analysisErrors.delete(key);
    this.changed();
    // Stopped, or the canvas moved on: what comes back then says nothing about it now.
    const current = () => this.explorer.checking.get(key) === token;
    call<AnalysisRun | null>("canvas.analyze", { key, token }).then(
      (run) => {
        if (!current()) return;
        this.explorer.checking.delete(key);
        if (run) this.explorer.reports.set(key, run);
        this.changed();
      },
      (error) => {
        if (!current()) return;
        this.explorer.checking.delete(key);
        this.explorer.analysisErrors.set(key, messageOf(error));
        this.changed();
      },
    );
  }

  /** Whether a finding's path is the one path the canvas is showing. */
  showingFinding(key: string, findingId: string): boolean {
    this.track();
    const hops = this.explorer.reports.get(key)?.walks[findingId]?.hops;
    const walk = this.explorer.walk;
    return this.pathView() && walk !== null && hops !== undefined && sameHops(walk.hops, hops);
  }

  /** Show a finding's candidate path, as a walk Path Explorer can go on from. */
  showFinding(key: string, findingId: string, target: number) {
    const run = this.explorer.reports.get(key);
    const finding = run?.report.findings.find((f) => f.finding_id === findingId);
    const walk = run?.walks[findingId];
    if (!finding || !walk) return;
    this.explorer.pushView(this.view());
    this.replaceCanvas(walk.graph.nodes, walk.graph.edges);
    this.explorer.walk = walk;
    this.explorer.findingPath = finding.path_refs ? { hops: walk.hops, refs: finding.path_refs } : null;
    // The filters that find this path again, so that saving or walking on from here means the same thing.
    if (finding.walk) {
      this.explorer.direction = finding.walk.direction;
      this.explorer.types = [...new Set(finding.walk.types)].sort();
      this.explorer.maxHops = clampHops(finding.walk.max_hops);
    }
    this.pathView.set(true);
    this.changed();
    this.selectNode(target);
    this.refreshInspection();
  }

  /** Narrow the canvas to the path the last walk took to `target`. */
  async showPath(target: number) {
    const walk = this.explorer.walk;
    if (!walk) return;
    let path: GraphData | null;
    try {
      path = await call<GraphData | null>("canvas.path", { walk, target });
    } catch (error) {
      toastError(messageOf(error));
      return;
    }
    // The walk moved on while Rust answered: the path is of a walk no longer shown.
    if (!path || this.explorer.walk !== walk) return;
    this.explorer.pushView(this.view());
    this.replaceCanvas(path.nodes, path.edges);
    this.pathView.set(true);
    this.changed();
    this.selectNode(target);
  }

  /** Return to the canvas as it was before the last walk or path. */
  goBack() {
    const view = this.explorer.popView();
    if (!view) return;
    this.explorer.walk = view.walk;
    this.explorer.error = null;
    this.replaceCanvas(view.nodes, view.edges);
    this.pathView.set(false);
    this.changed();
    // Back where the person was, with the panel still in reach.
    this.selectNode(view.selected);
    this.refreshInspection();
  }

  /** Put text on the clipboard: evidence, a finding. */
  copy(text: string) {
    void Clipboard.writeText(text);
  }
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
