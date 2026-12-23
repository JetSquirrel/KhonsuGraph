/**
 * The graph canvas: a result's nodes and relationships drawn with nsh-graph, with the inspector, walks,
 * investigations and plugin analyses around it. One canvas per query tab, and one per `graph` panel of a
 * page.
 *
 * A canvas is an object the owner keeps (`createGraphCanvas()`) and a view that draws it
 * (`<GraphCanvasView canvas={…} />`), so its nodes, layout and selection outlive the view being hidden.
 *
 * Drag the background to pan, scroll to zoom, drag a node to move it. Click a node or relationship to
 * inspect it; double-click a node to add its neighbors around it. Expanding never moves nodes already
 * on the canvas. Grouping by a node property outlines each value's nodes; double-click a collapsed
 * group to open it again.
 */
import { cleanup, computed, effect, Overlay, Text, untracked, View, type JSX } from "nsh";
import { Maximize2, Minimize2 } from "nsh-icon-lucide";
import { GraphView } from "nsh-graph";
import { tr, trf } from "../i18n";
import type { GraphData, GraphEdge, GraphNode, Json, SavedQuery } from "../types";
import { Button, IconButton, Swatch } from "../ui";
import { GraphCanvasModel, NODE_LIMIT, type CanvasEvent } from "./canvas";
import { Inspector } from "./Inspector";
import { groupKeys, type NodeStyle } from "./nodes";
import { CheckMenu, say } from "./parts";

export { NODE_LIMIT, type CanvasEvent, type NodeStyle };

export interface GraphCanvas {
  /** Replaces what the canvas shows with a result's graph. */
  setData(data: GraphData): void;
  /** The query whose result this is: saved with an investigation. */
  setQuery(query: SavedQuery | null): void;
  /** Shows a reopened investigation: `saved` is the `.investigation` file, `reopened` what running it again gave. */
  restoreInvestigation(saved: Json, reopened: Json): void;
  /** Page looks: which labels to caption (`labels`) and which to highlight. */
  setLook(labels: string | null, highlight: string | null): void;
  /** Caption and grouping properties, and whether to draw without the canvas's own inspector. */
  configure(captionKey: string | null, groupKey: string | null, compact: boolean): void;
  /** Colors and sizes the nodes by their properties; takes effect with the next `setData`. Call after `configure`. */
  setStyle(style: NodeStyle): void;
  setGroupKey(key: string | null): void;
  setCompact(compact: boolean): void;
  /** What the canvas holds, for `khonsu open --state`: `{nodes, edges, hidden, selected, group, path}`. */
  summary(): Json;
  onEvent(listener: (event: CanvasEvent) => void): () => void;
  /** A node on the canvas by its HawDB id. */
  node(id: number): GraphNode | undefined;
  /** Selects a node as a click on it would; `null` clears the selection. */
  selectNode(id: number | null): void;
}

export function createGraphCanvas(): GraphCanvas {
  return new GraphCanvasModel();
}

export function GraphCanvasView(props: { canvas: GraphCanvas; class?: string }): JSX.Element {
  // A view draws one canvas for as long as it is mounted.
  const canvas = props.canvas as GraphCanvasModel;
  return (
    <View class={`min-h-0 min-w-0 flex-1 ${props.class ?? ""}`}>
      <If
        when={canvas.maximized()}
        else={<Body canvas={canvas} />}
      >
        {/* The panel keeps a note where the canvas was. */}
        <View class="flex-1 items-center justify-center">
          <Text class="text-sm text-muted-foreground">{tr("canvas.maximized_note")}</Text>
        </View>
        {/* Over everything below the title bar, so the window's own buttons stay in reach. */}
        <Overlay class="absolute inset-x-0 bottom-0 top-10 border-t border-border bg-background" onCancel={() => canvas.toggleMaximized()} testID="graph-canvas-maximized">
          <Body canvas={canvas} />
        </Overlay>
      </If>
    </View>
  );
}

/** The canvas as drawn: the graph, its toolbar, legend and note, and the inspector beside it. */
function Body(props: { canvas: GraphCanvasModel }) {
  const canvas = props.canvas;
  const data = computed(() => canvas.drawn());
  const keys = computed(() => groupKeys(canvas.allNodes()));
  const grouping = () => canvas.groupKey() !== null;
  const walkWarning = () => canvas.explored().warnings().map(say).join(" · ");
  const note = () => {
    const warning = walkWarning();
    if (warning !== "") return warning;
    if (canvas.hidden() > 0) return trf("canvas.truncated", canvas.nodeCount(), canvas.nodeCount() + canvas.hidden());
    return tr(canvas.compact() ? "canvas.compact_hint" : "canvas.hint");
  };
  const groupItems = () => [
    { id: "", label: tr("canvas.group_none"), checked: !grouping() },
    ...keys().map((key, i) => ({ id: key, label: key, checked: canvas.groupKey() === key, separated: i === 0 })),
  ];

  // The view is new, the canvas may not be: put its nodes and selection back once nsh-graph has the data.
  const restoring = setTimeout(() => canvas.restoreView(), 0);
  // Where the nodes came to rest is what a later view puts back.
  effect(() => {
    if (!canvas.controller.settling()) untracked(() => canvas.rememberPositions());
  });
  cleanup(() => {
    clearTimeout(restoring);
    canvas.rememberPositions();
  });

  return (
    <View class="size-full flex-row">
      <View class="relative h-full min-w-0 flex-1 overflow-hidden" testID="graph-canvas">
        <GraphView<GraphNode, GraphEdge>
          data={data()}
          controller={canvas.controller}
          colorBy={grouping() ? "group" : "category"}
          groupHulls={grouping()}
          labelMode={canvas.labelMode()}
          edgeLabels
          multiSelect={false}
          onSelectionChange={(selection) => canvas.onSelection(selection)}
          onHover={(target) => canvas.hovering.set(target !== null && target.kind !== "background")}
          onNodeActivate={(node) => {
            const id = Number(node.id);
            if (Number.isInteger(id)) canvas.expand(id);
          }}
          accessibilityLabel="Graph"
          testID="graph-view"
          style={{ flex: 1 }}
        />
        <View class="absolute left-2 top-2 flex-row flex-wrap gap-1" style={{ pointerEvents: "box-none" }}>
          <Button size="sm" variant="outline" label={tr("canvas.fit")} onPress={() => canvas.controller.fit()} testID="canvas-fit" />
          <Button size="sm" variant="outline" label={tr("canvas.relayout")} onPress={() => canvas.controller.relayout()} testID="canvas-relayout" />
          <If when={canvas.explored().canGoBack() && canvas.explored().running === null}>
            <Button size="sm" variant="outline" label={tr("explore.back")} onPress={() => canvas.goBack()} testID="explore-back" />
          </If>
          <If when={keys().length > 0 || grouping()}>
            <CheckMenu
              label={grouping() ? trf("canvas.group_by", canvas.groupKey() ?? "") : tr("canvas.group")}
              items={groupItems()}
              onSelect={(key) => canvas.setGroupKey(key === "" ? null : key)}
              testID="canvas-group"
            />
          </If>
          <If when={grouping()}>
            <Button size="sm" variant="outline" label={tr("canvas.collapse_groups")} onPress={() => canvas.controller.collapseAllGroups()} testID="canvas-collapse" />
            <Button size="sm" variant="outline" label={tr("canvas.expand_groups")} onPress={() => canvas.controller.expandAllGroups()} testID="canvas-expand-groups" />
          </If>
        </View>
        <View class="absolute right-2 top-2 items-end gap-1" style={{ pointerEvents: "box-none" }}>
          <If when={canvas.canFillWindow()}>
            <IconButton
              size="sm"
              icon={canvas.maximized() ? Minimize2 : Maximize2}
              label={tr(canvas.maximized() ? "canvas.restore" : "canvas.maximize")}
              onPress={() => canvas.toggleMaximized()}
              testID="canvas-maximize"
            />
          </If>
          <If when={canvas.legend().length > 0}>
            <View class="gap-1 rounded-md border border-border bg-background p-2" testID="canvas-legend">
              <Each of={canvas.legend()} key={(entry) => `${entry.none === undefined ? "v" : "n"}:${entry.label}`}>
                {(entry) => (
                  <View class="flex-row items-center gap-1.5">
                    <Swatch color={entry().color} size={10} />
                    <Text class="flex-1 text-xs text-foreground">{entry().none === undefined ? entry().label : trf("canvas.no_value", entry().label)}</Text>
                    <Text class="pl-3 text-xs text-muted-foreground tabular-nums">{String(entry().count)}</Text>
                  </View>
                )}
              </Each>
            </View>
          </If>
        </View>
        <View class="absolute bottom-2 left-2 max-w-[95%] rounded-md border border-border bg-background px-2 py-0.5" style={{ pointerEvents: "none" }}>
          <Text class={`text-xs ${walkWarning() !== "" ? "text-warning" : "text-muted-foreground"}`} testID="canvas-note">
            {note()}
          </Text>
        </View>
      </View>
      <If when={!canvas.compact() || canvas.maximized()}>
        <Inspector canvas={canvas} />
      </If>
    </View>
  );
}
