/**
 * A window holding one graph canvas and nothing else, for the canvas's own tests (`Canvas.test.tsx`).
 *
 * The app never imports this file, so it is not in what ships. The graph is drawn on a `<Canvas>`, where
 * a test cannot press a node; the buttons here do what a click or a page would, through the same
 * calls.
 */
import { mount, signal, Text, View } from "nsh";
import { Button as BaseButton } from "nsh/base";
import { Window } from "nsh/desktop";
import { setNativeBackend, type NativeBackend } from "nsh-graph";
import * as graphNative from "nsh-graph/native";
import { call } from "../native";
import type { GraphData, Json, QueryResult } from "../types";
import { Toasts } from "../ui";
import { GraphCanvasModel, type CanvasEvent } from "./canvas";
import { caption } from "./nodes";

// Beside the test graph, in the run's own folder (the test runtime has no `process.env`).
let graphPath = "";
import { createGraphCanvas, GraphCanvasView } from "./index";

setNativeBackend(graphNative as unknown as NativeBackend);

async function read(text: string): Promise<GraphData> {
  const result = await call<QueryResult>("query.read", { language: "cypher", text });
  return result.graph ?? { nodes: [], edges: [] };
}

function Harness() {
  const canvas = createGraphCanvas() as GraphCanvasModel;
  const shown = signal(true);
  const ready = signal(false);
  const events = signal<string[]>([]);
  const summary = signal("");
  const failure = signal("");
  canvas.onEvent((event: CanvasEvent) =>
    events.update((list) => [...list, event.kind === "select" ? `select:${event.node}:${event.record ? caption(event.record, null) : ""}` : `maximize:${event.on}`]),
  );

  const act = (id: string, run: () => unknown) => (
    <BaseButton
      testID={id}
      onPress={() => {
        // A step that fails says so on screen, where the test that took it reads it.
        void (async () => run())().catch((error) => failure.set(String(error)));
      }}
      class="h-6 rounded border border-border px-1"
    >
      <Text class="text-xs text-foreground">{id}</Text>
    </BaseButton>
  );
  const byName = (name: string) => canvas.allNodes().find((node) => node.properties.name === name)?.id ?? null;
  const everything = () => read("MATCH (n) OPTIONAL MATCH (n)-[r]->(m) RETURN n, r, m");

  void (async () => {
    const stored = await call<{ lastOpened: string | null }>("settings.load");
    if (stored.lastOpened) {
      await call("graph.open", { path: stored.lastOpened });
      graphPath = stored.lastOpened;
    }
    canvas.setData(await everything());
    ready.set(true);
  })();

  return (
    <View class="flex-1 bg-background">
      <View class="flex-row flex-wrap gap-1 p-1">
        <If when={ready()}>
          <Text testID="ready">ready</Text>
        </If>
        <Each of={["Ada", "Grace", "Linus", "Acme", "Globex"]}>{(name) => act(`select-${name()}`, () => canvas.selectNode(byName(name())))}</Each>
        {act("select-none", () => canvas.selectNode(null))}
        {act("select-edge", () => {
          const knows = canvas.drawn().edges.find((edge) => edge.caption === "KNOWS");
          if (knows?.id) canvas.selectEdge(Number(knows.id));
        })}
        {act("activate-Ada", () => {
          const id = byName("Ada");
          if (id !== null) canvas.expand(id);
        })}
        {act("load-all", async () => canvas.setData(await everything()))}
        {/* Relationships whose far ends the result leaves out. */}
        {act("load-ada-edges", async () => canvas.setData(await read("MATCH (a:Person {name: 'Ada'})-[r]->() RETURN a, r")))}
        {act("load-ada", async () => canvas.setData(await read("MATCH (a:Person {name: 'Ada'}) RETURN a")))}
        {/* Four nodes that are in no graph, two to a team: enough of a shared value to group by. */}
        {act("load-teams", () =>
          canvas.setData({
            nodes: [1, 2, 3, 4].map((id) => ({ id: 9000 + id, labels: ["Member"], properties: { name: `m${id}`, team: id <= 2 ? "red" : "blue" } })),
            edges: [{ id: 9900, source: 9001, target: 9003, rel_type: "PAIRS", properties: {} }],
          }),
        )}
        {act("toggle-view", () => shown.update((on) => !on))}
        {act("page-look", async () => {
          canvas.configure("city", "community", true);
          canvas.setStyle({ color: "city", colors: [["London", "good"]], size: "community" });
          canvas.setLook("all", "none");
          canvas.setData(await read("MATCH (n:Person) RETURN n"));
        })}
        {act("page-enlarge", () => canvas.setCompact(false))}
        {act("plain-look", async () => {
          canvas.configure(null, null, false);
          canvas.setLook(null, null);
          canvas.setData(await everything());
        })}
        {act("save", () => {
          const node = canvas.selectedNode();
          if (node !== null) return canvas.saveInvestigationTo(node, `${graphPath}-saved.investigation`);
        })}
        {act("reopen", async () => {
          const { saved } = await call<{ saved: Json }>("shell.loadInvestigation", { path: `${graphPath}-saved.investigation` });
          canvas.restoreInvestigation(saved, await call<Json>("shell.reopenInvestigation", { saved }));
        })}
        {act("summarize", () => summary.set(JSON.stringify(canvas.summary())))}
      </View>
      <Text testID="summary">{summary()}</Text>
      <Text testID="failure">{failure()}</Text>
      <Text testID="events">{events().join(" ")}</Text>
      <If when={shown()}>
        <GraphCanvasView canvas={canvas} />
      </If>
      <Toasts />
    </View>
  );
}

mount(() => <Window id="main">{Harness}</Window>);
