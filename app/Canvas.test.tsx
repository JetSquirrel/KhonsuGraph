import { expect, open, test } from "nsh/test";

// Run with ./test.sh: it gives the window settings and a graph of its own (three people, two companies).
// These open the canvas's own harness (`src/canvas/harness.tsx`): a window with one canvas, and buttons
// that do what a click on a node would.
const DESKTOP = { width: 1440, height: 900, platform: "macos" as const };

async function canvas() {
  const app = await open("./src/canvas/harness.tsx", DESKTOP);
  await app.waitFor("id:ready");
  await app.waitFor("text:Company");
  return app;
}

const text = (app: Awaited<ReturnType<typeof canvas>>) => app.texts().join("\n");

test("canvas: a result is drawn with its legend, toolbar and hint", async () => {
  const app = await canvas();
  expect(app.shows("id:graph-view")).toBe(true);
  expect(app.shows("id:canvas-fit")).toBe(true);
  expect(app.shows("id:canvas-relayout")).toBe(true);
  expect(app.shows("id:canvas-maximize")).toBe(true);
  // The legend counts nodes by label.
  expect(app.shows("id:canvas-legend")).toBe(true);
  expect(text(app)).toContain("Person");
  expect(text(app)).toContain("Double-click a node to expand it");
  // Nothing is selected, so there is no inspector and nothing to go back to.
  expect(app.shows("id:inspector")).toBe(false);
  expect(app.shows("id:explore-back")).toBe(false);
  await app.press("id:summarize");
  await app.waitFor("text:{\"nodes\":5,\"edges\":5,\"hidden\":0,\"selected\":null,\"group\":null,\"path\":false}");
});

const summary = async (app: Awaited<ReturnType<typeof canvas>>) => {
  await app.press("id:summarize");
  return JSON.parse(app.texts().find((t) => t.startsWith("{\"nodes\"")) ?? "{}");
};

test("canvas: selecting a node shows its inspector with evidence and properties", async () => {
  const app = await canvas();
  await app.press("id:select-Ada");
  await app.waitFor("id:inspector");
  await app.waitFor("id:evidence");
  expect(text(app)).toMatch(/Person #\d+/);
  // Evidence says what is missing instead of leaving it out.
  expect(text(app)).toContain("Evidence ID");
  expect(text(app)).toMatch(/node-internal:\d+/);
  expect(text(app)).toContain("Not supplied");
  expect(text(app)).toContain("An internal ID, which a rebuild can change");
  // Its properties.
  await app.waitFor("id:property-city");
  expect(text(app)).toContain("London");
  // The owner hears which node, with the node itself.
  expect(text(app)).toMatch(/select:\d+:Ada/);
  // Copying the evidence puts its JSON on the clipboard.
  await app.press("id:evidence-copy");
  await app.waitUntil(() => (app.clipboard() ?? "").includes("\"evidence_id\""));
  // Path Explorer and the expand button are there for a node.
  expect(app.shows("id:path-explorer")).toBe(true);
  expect(app.shows("id:expand-node")).toBe(true);

  await app.press("id:select-none");
  await app.waitUntil(() => !app.shows("id:inspector"));
  expect(text(app)).toContain("select:null:");
});

test("canvas: selecting a relationship shows its ends and no explorer", async () => {
  const app = await canvas();
  await app.press("id:select-edge");
  await app.waitFor("id:inspector-ends");
  expect(text(app)).toMatch(/→ KNOWS #\d+/);
  expect(text(app)).toMatch(/#\d+ → #\d+/);
  await app.waitFor("id:evidence");
  expect(text(app)).toMatch(/rel-internal:\d+/);
  expect(app.shows("id:path-explorer")).toBe(false);
  expect(app.shows("id:expand-node")).toBe(false);
});

test("canvas: relationship ends a result left out are fetched", async () => {
  const app = await canvas();
  await app.press("id:load-ada-edges");
  // Ada with her two relationships: Grace and Acme come with them.
  await app.waitUntil(() => text(app).includes("Company"));
  expect(await summary(app)).toMatchObject({ nodes: 3, edges: 2 });
});

test("canvas: expanding a node adds its neighbors", async () => {
  const app = await canvas();
  await app.press("id:load-ada");
  await app.waitUntil(() => !text(app).includes("Company"));
  expect(await summary(app)).toMatchObject({ nodes: 1, edges: 0 });
  await app.press("id:select-Ada");
  await app.waitFor("id:expand-node");
  await app.press("id:expand-node");
  await app.waitUntil(() => text(app).includes("Company"));
  expect(await summary(app)).toMatchObject({ nodes: 3, edges: 2 });
});

test("canvas: path explorer walks, shows the path to a node, narrows to it and goes back", async () => {
  const app = await canvas();
  await app.press("id:load-ada");
  await app.waitUntil(() => !text(app).includes("Company"));
  await app.press("id:select-Ada");
  await app.waitFor("id:path-explorer");
  expect(text(app)).toContain("Up to 3 hops");
  expect(text(app)).toContain("All relationship types");

  // Hops stay within the engine's limits.
  await app.press("id:explore-fewer");
  await app.press("id:explore-fewer");
  await app.press("id:explore-fewer");
  expect(text(app)).toContain("Up to 1 hops");
  await app.press("id:explore-more");
  await app.press("id:explore-more");
  expect(text(app)).toContain("Up to 3 hops");

  // The graph's relationship types are offered as filters.
  await app.press("id:explore-types");
  await app.waitFor("id:explore-types-KNOWS");
  await app.press("id:explore-types-KNOWS");
  await app.waitFor("text:Relationship types: 1");

  await app.press("id:explore-run");
  // Only KNOWS: Ada → Grace → Linus.
  await app.waitFor("text:Nodes: 3, relationships: 2, depth: 2");
  expect(await summary(app)).toMatchObject({ nodes: 3, edges: 2 });
  expect(app.shows("id:explore-back")).toBe(true);

  // The walk's path to another node, in words.
  await app.press("id:select-Linus");
  await app.waitFor("id:explore-path");
  expect(text(app)).toContain("Ada -[KNOWS]-> Grace");
  expect(text(app)).toContain("Grace -[KNOWS]-> Linus");
  expect(text(app)).toContain("A path in the data, not proof that it can be reached");
  await app.press("id:evidence-copy-path");
  await app.waitUntil(() => (app.clipboard() ?? "").includes("fewest hops in a bounded walk"));

  // Following every type from Ada again adds the companies.
  await app.press("id:explore-types");
  await app.press("id:explore-types-KNOWS");
  await app.waitFor("text:All relationship types");
  await app.press("id:select-Ada");
  await app.press("id:explore-run");
  await app.waitFor("text:Nodes: 5, relationships: 5, depth: 3");
  expect(await summary(app)).toMatchObject({ nodes: 5, edges: 5 });

  // Only the path to Linus.
  await app.press("id:select-Linus");
  await app.waitFor("id:explore-show-path");
  await app.press("id:explore-show-path");
  await app.waitUntil(() => !text(app).includes("Company"));
  const narrowed = await summary(app);
  expect(narrowed).toMatchObject({ nodes: 3, edges: 2, path: true });
  expect(narrowed.selected.kind).toBe("node");
  // The path is showing, so it is not offered again.
  expect(app.shows("id:explore-show-path")).toBe(false);

  // Back to the walk, then to the walk before, then to Ada alone.
  await app.press("id:explore-back");
  await app.waitUntil(() => text(app).includes("Company"));
  expect(await summary(app)).toMatchObject({ nodes: 5, edges: 5, path: false });
  await app.press("id:explore-back");
  expect(await summary(app)).toMatchObject({ nodes: 3, edges: 2 });
  await app.press("id:explore-back");
  expect(await summary(app)).toMatchObject({ nodes: 1, edges: 0 });
  expect(app.shows("id:explore-back")).toBe(false);
});

test("canvas: added starts replace the selection as where a walk begins", async () => {
  const app = await canvas();
  await app.press("id:select-Linus");
  await app.waitFor("id:explore-start");
  expect(text(app)).toContain("Add as a start");
  await app.press("id:explore-start");
  await app.waitFor("text:Starts: 1");
  expect(text(app)).toContain("Remove from starts");
  await app.press("id:explore-in");
  // Walked from Linus against the arrows, whatever is selected: Grace, then Ada.
  await app.press("id:select-Acme");
  await app.press("id:explore-run");
  await app.waitFor("text:Nodes: 3, relationships: 2, depth: 2");
  // Acme was not reached, so there is no path to it.
  expect(app.shows("id:explore-path")).toBe(false);
});

test("canvas: an investigation is saved to a file and reopens with its walk and path", async () => {
  const app = await canvas();
  await app.press("id:load-ada");
  await app.waitUntil(() => !text(app).includes("Company"));
  await app.press("id:select-Ada");
  await app.waitFor("id:investigation-save");
  await app.press("id:explore-run");
  await app.waitFor("text:Nodes: 5, relationships: 5, depth: 3");
  await app.press("id:select-Linus");
  await app.waitFor("id:explore-path");
  await app.press("id:save");
  await app.waitFor("id:toast-success");
  expect(text(app)).toContain("Investigation saved: ");
  expect(text(app)).toContain("-saved.investigation");

  await app.press("id:load-all");
  await app.press("id:reopen");
  // The saved path to Linus, and nothing alarming since the graph has not changed.
  await app.waitUntil(() => !text(app).includes("Company"));
  const reopened = await summary(app);
  expect(reopened).toMatchObject({ nodes: 3, edges: 2, path: true });
  await app.waitFor("id:explore-status");
  expect(text(app)).toContain("Reopened investigation");
  expect(text(app)).not.toContain("The graph has changed since this was saved");
  expect(text(app)).toContain("Grace -[KNOWS]-> Linus");
});

test("canvas: grouping by a shared property offers collapse and expand", async () => {
  const app = await canvas();
  // Three people in two communities is too few of a shared value to offer.
  expect(app.shows("id:canvas-group")).toBe(false);
  await app.press("id:load-teams");
  await app.waitFor("id:canvas-group");
  expect(app.shows("id:canvas-collapse")).toBe(false);
  await app.press("id:canvas-group");
  // `team` is shared two and two; names are not offered.
  await app.waitFor("id:canvas-group-team");
  expect(app.shows("id:canvas-group-name")).toBe(false);
  await app.press("id:canvas-group-team");
  await app.waitFor("text:Group: team");
  expect(app.shows("id:canvas-collapse")).toBe(true);
  expect(app.shows("id:canvas-expand-groups")).toBe(true);
  expect(await summary(app)).toMatchObject({ group: "team" });
  await app.press("id:canvas-collapse");
  await app.press("id:canvas-expand-groups");
  await app.press("id:canvas-group");
  await app.press("id:canvas-group-");
  await app.waitUntil(() => !app.shows("id:canvas-collapse"));
  expect(await summary(app)).toMatchObject({ group: null });
});

test("canvas: filling the window leaves a note in place and Esc brings it back", async () => {
  const app = await canvas();
  await app.press("id:select-Ada");
  await app.waitFor("id:inspector");
  await app.press("id:canvas-maximize");
  await app.waitFor("id:graph-canvas-maximized");
  expect(text(app)).toContain("The graph fills the window; press Esc to return");
  expect(text(app)).toContain("maximize:true");
  // Still the same canvas: its selection and inspector came along.
  expect(app.shows("id:inspector")).toBe(true);
  expect(text(app)).toContain("London");
  await app.press("id:canvas-maximize");
  await app.waitUntil(() => !app.shows("id:graph-canvas-maximized"));
  expect(text(app)).toContain("maximize:false");
  expect(app.shows("id:inspector")).toBe(true);
  expect(await summary(app)).toMatchObject({ nodes: 5, edges: 5 });
  // Escape leaves it too.
  await app.press("id:canvas-maximize");
  await app.waitFor("id:graph-canvas-maximized");
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("id:graph-canvas-maximized"));
});

test("canvas: a canvas keeps its nodes and selection while no view draws it", async () => {
  const app = await canvas();
  await app.press("id:select-Grace");
  await app.waitFor("id:inspector");
  await app.press("id:toggle-view");
  await app.waitUntil(() => !app.shows("id:graph-view"));
  const hidden = await summary(app);
  expect(hidden).toMatchObject({ nodes: 5, edges: 5 });
  expect(hidden.selected.kind).toBe("node");
  await app.press("id:toggle-view");
  await app.waitFor("id:graph-view");
  await app.waitFor("id:inspector");
  expect(text(app)).toContain("New York");
  expect((await summary(app)).selected).toEqual(hidden.selected);
});

test("canvas: a page panel is compact, with its own captions, colors and legend", async () => {
  const app = await canvas();
  await app.press("id:page-look");
  await app.waitFor("text:Scroll to zoom; hover to see names");
  // The legend lists the color property's values, not labels.
  await app.waitFor("text:Helsinki");
  expect(text(app)).not.toContain("Company");
  // A page panel has its own enlarge button, and no inspector.
  expect(app.shows("id:canvas-maximize")).toBe(false);
  await app.press("id:select-Ada");
  expect(app.shows("id:inspector")).toBe(false);
  expect(text(app)).toMatch(/select:\d+:Ada/);
  expect(await summary(app)).toMatchObject({ nodes: 3, edges: 0, group: "community" });
  expect(text(app)).toContain("Group: community");
  // Enlarged, the inspector is beside it.
  await app.press("id:page-enlarge");
  await app.waitFor("id:inspector");
  expect(text(app)).toContain("Double-click a node to expand it");
});
