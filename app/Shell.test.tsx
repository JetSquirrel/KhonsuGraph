import { expect, open, test } from "nsh/test";
import { browseQuery, graphSampleQuery, overviewLabels, sampleForLabel } from "./src/shell/queries";

// Run with ./test.sh: it gives the window settings and a graph of its own (3 Person, 2 Company).
const DESKTOP = { width: 1440, height: 900, platform: "macos" as const };

/** What the test graph holds, as the window says it. */
const COUNTS = "5 nodes, 5 relationships";

type App = Awaited<ReturnType<typeof open>>;

/**
 * The window on its home page with the test graph open and its schema read. The tests share one settings
 * directory, so a test that closed the graph, made another, or left work in a tab is what the next one
 * starts from.
 */
async function start(): Promise<App> {
  const app = await open("./App.tsx", DESKTOP);
  await app.waitUntil(() => app.shows("id:status-counts") || app.shows("id:status-no-graph"));
  if (!app.texts().includes("— people")) {
    // The recent list names it; with a graph of another name open, that list is on the home page.
    if (!app.shows("id:home")) await app.press("id:go-home");
    await app.waitFor("id:home-recent");
    const path = app.texts().find((text) => /[\\/]people$/.test(text)) ?? "";
    await app.press("id:open-menu");
    await app.waitFor("id:menu-open-graph");
    await app.press("id:menu-open-graph");
    await app.waitFor("id:graph-form-open");
    await app.type("id:graph-path-input", path);
    await app.waitFor("id:graph-check-ok");
    await app.press("id:graph-submit");
    await app.waitFor("text:— people");
  }
  await app.waitFor(`text:${COUNTS}`);
  if (!app.shows("id:home")) await app.press("id:go-home");
  await app.waitFor("id:home-counts");
  return app;
}

/** The open graph's path, as the status bar shows it. */
function graphPath(app: App): string {
  const path = app.texts().find((text) => /^(\/|[A-Za-z]:\\)/.test(text));
  if (!path) throw new Error("the status bar shows no graph path");
  return path;
}

test("shell: the home page's browse query is bounded", () => {
  expect(browseQuery()).toBe("MATCH (n)\nRETURN n\nLIMIT 100");
});

test("shell: the graph sample asks for relationships only when there are some", () => {
  expect(graphSampleQuery(0)).toBe("MATCH (n)\nRETURN n\nLIMIT 200");
  expect(graphSampleQuery(3)).toBe("MATCH (n)-[r]->(m)\nRETURN n, r, m\nLIMIT 200");
});

test("shell: a label's sample quotes a name that is not a plain identifier", () => {
  expect(sampleForLabel("Person")).toBe("MATCH (n:Person)\nRETURN n\nLIMIT 100");
  expect(sampleForLabel("Line Item")).toBe("MATCH (n:`Line Item`)\nRETURN n\nLIMIT 100");
});

test("shell: the overview names the most used node types and counts the rest", () => {
  const labels = Array.from({ length: 10 }, (_, i) => ({ name: `L${i}`, count: i === 9 ? 50 : 1, properties: [] }));
  const { shown, more } = overviewLabels({ node_count: 59, relationship_count: 0, labels, relationship_types: [], tables: [] });
  expect(shown.length).toBe(8);
  expect(shown[0].name).toBe("L9");
  expect(shown[1].name).toBe("L0");
  expect(more).toBe(2);
});

test("shell: the title bar and status bar show the open graph", async () => {
  const app = await start();
  expect(app.shows("id:graph-path")).toBe(true);
  expect(app.texts()).toContain(COUNTS);
  expect(app.texts().some((text) => /^KhonsuGraph \d+\.\d+\.\d+ · HawDB /.test(text))).toBe(true);
  expect(app.shows("id:read-only-badge")).toBe(false);
  expect(app.shows("id:update-check")).toBe(true);
});

test("shell: the home page gives the open graph's overview and the recent graphs", async () => {
  const app = await start();
  await app.waitFor("id:home-overview");
  await app.waitFor("id:home-counts");
  expect(app.shows("id:home-label-Person")).toBe(true);
  expect(app.shows("text:Person · 3")).toBe(true);
  expect(app.shows("text:Company · 2")).toBe(true);
  expect(app.shows("id:home-browse")).toBe(true);
  expect(app.shows("id:home-graph")).toBe(true);
  expect(app.shows("id:home-add-data")).toBe(false);
  expect(app.shows("id:recent-0")).toBe(true);
});

test("shell: browsing nodes from home leaves home and Home brings it back", async () => {
  const app = await start();
  await app.waitFor("id:home-browse");
  await app.press("id:home-browse");
  await app.waitUntil(() => !app.shows("id:home"));
  await app.press("id:go-home");
  await app.waitFor("id:home");
  // The tab now holds a query of the app's, not the person's: nothing to continue.
  expect(app.shows("id:home-write")).toBe(true);
});

test("shell: the Open menu reopens the graph read-only and back", async () => {
  const app = await start();
  await app.press("id:open-menu");
  await app.waitFor("id:menu-open-graph");
  expect(app.shows("id:menu-open-page")).toBe(true);
  expect(app.shows("id:menu-open-investigation")).toBe(true);
  expect(app.shows("id:menu-add-source")).toBe(true);
  expect(app.shows("text:Reopen Read-Only")).toBe(true);
  await app.press("id:menu-reopen");
  await app.waitFor("id:read-only-badge");
  await app.press("id:open-menu");
  await app.waitFor("text:Reopen for Writing");
  // A graph open read-only takes no data sources.
  expect(app.shows("id:menu-add-source")).toBe(false);
  await app.press("id:menu-reopen");
  await app.waitUntil(() => !app.shows("id:read-only-badge"));
});

test("shell: closing the graph leaves the home page with nothing open", async () => {
  const app = await start();
  await app.press("id:open-menu");
  await app.waitFor("id:menu-close-graph");
  await app.press("id:menu-close-graph");
  await app.waitFor("id:status-no-graph");
  expect(app.shows("text:No graph open")).toBe(true);
  expect(app.shows("id:home-overview")).toBe(false);
  expect(app.shows("id:graph-path")).toBe(false);
  // With no graph there is nothing to make a query in.
  await app.press("id:new-menu");
  await app.waitFor("id:menu-new-graph");
  expect(app.shows("id:menu-new-cypher")).toBe(false);
});

test("shell: the Open graph dialog checks a path before trying it", async () => {
  const app = await start();
  const path = graphPath(app);
  await app.press("id:welcome-open");
  await app.waitFor("id:graph-form-open");
  expect(app.enabled("id:graph-submit")).toBe(false);
  await app.type("id:graph-path-input", "/no/such/folder");
  await app.waitFor("id:graph-check-warning");
  expect(app.shows("text:This path doesn't exist.")).toBe(true);
  expect(app.enabled("id:graph-submit")).toBe(false);
  // Someone who picked something else is offered Import instead.
  expect(app.shows("id:graph-import-instead")).toBe(true);
  await app.clear("id:graph-path-input");
  await app.type("id:graph-path-input", `"${path}"`);
  await app.waitFor("id:graph-check-ok");
  expect(app.shows("id:graph-check-warning")).toBe(false);
  expect(app.enabled("id:graph-submit")).toBe(true);
  await app.press("id:graph-submit");
  await app.waitUntil(() => !app.shows("id:graph-form-open"));
  await app.waitFor("id:status-counts");
});

test("shell: the New graph dialog says where the graph will go and creates it", async () => {
  const app = await start();
  const parent = graphPath(app).replace(/[\\/][^\\/]+$/, "");
  await app.press("id:new-menu");
  await app.waitFor("id:menu-new-graph");
  await app.press("id:menu-new-graph");
  await app.waitFor("id:graph-form-new");
  // A place beside the recent graph is suggested once it is known to work.
  await app.waitUntil(() => app.value("id:graph-path-input") === parent, { timeout: 20000 });
  expect(app.enabled("id:graph-submit")).toBe(false);
  await app.type("id:graph-name-input", "people");
  await app.waitFor("id:graph-new-problem");
  expect(app.enabled("id:graph-submit")).toBe(false);
  await app.clear("id:graph-name-input");
  await app.type("id:graph-name-input", "fresh");
  await app.waitFor("id:graph-will-create");
  expect(app.texts().some((text) => text.startsWith("Will create: ") && text.endsWith("fresh"))).toBe(true);
  await app.press("id:graph-submit");
  await app.waitUntil(() => !app.shows("id:graph-form-new"), { timeout: 20000 });
  await app.waitFor("text:0 nodes, 0 relationships");
  // An empty graph open for writing offers to add data.
  await app.waitFor("id:home-add-data");
  expect(app.shows("id:home-browse")).toBe(false);
});

test("shell: Import CSV names a new graph first, or goes into the open one", async () => {
  const app = await start();
  await app.press("id:welcome-import");
  await app.waitFor("id:graph-form-import");
  expect(app.shows("text:Next")).toBe(true);
  expect(app.shows("text:Import into people")).toBe(true);
  await app.press("id:graph-cancel");
  await app.waitUntil(() => !app.shows("id:graph-form-import"));
});

test("shell: Command line & AI shows where things stand and copies the brief", async () => {
  const app = await start();
  await app.press("id:setup");
  await app.waitFor("id:setup-dialog");
  expect(app.shows("text:Terminal command")).toBe(true);
  expect(app.shows("id:command-status")).toBe(true);
  expect(app.shows("id:skill-status")).toBe(true);
  expect(app.shows("id:install-command")).toBe(true);
  await app.press("id:copy-brief");
  await app.waitUntil(() => (app.clipboard() ?? "").includes("open --state"));
  expect(app.clipboard()).toContain("KhonsuGraph is installed on this machine.");
  await app.waitFor("text:Copied. Paste it into your agent.");
});

test("shell: the language switch changes the window's words", async () => {
  const app = await start();
  expect(app.shows("text:Home")).toBe(true);
  await app.press("id:toggle-language");
  await app.waitFor("text:首页");
  expect(app.shows("text:5 个节点，5 条关系")).toBe(true);
  await app.press("id:toggle-language");
  await app.waitFor("text:Home");
});

test("shell: the interface size menu checks the size in use", async () => {
  const app = await start();
  await app.press("id:ui-size");
  await app.waitFor("id:menu-size-default");
  expect(String(app.accessibility("id:menu-size-default")?.checked ?? false)).toBe("true");
  await app.press("id:menu-size-large");
  await app.press("id:ui-size");
  await app.waitFor("id:menu-size-large");
  expect(String(app.accessibility("id:menu-size-large")?.checked ?? false)).toBe("true");
  expect(String(app.accessibility("id:menu-size-default")?.checked ?? false)).toBe("false");
  await app.press("id:menu-size-default");
});

test("shell: the theme and the sidebar toggle", async () => {
  const app = await start();
  const before = app.viewStyle("id:status-bar")?.backgroundColor;
  await app.press("id:toggle-theme");
  await app.waitUntil(() => app.viewStyle("id:status-bar")?.backgroundColor !== before);
  await app.press("id:toggle-theme");
  await app.waitUntil(() => app.viewStyle("id:status-bar")?.backgroundColor === before);
  expect(app.shows("label:Hide sidebar")).toBe(true);
  await app.press("id:toggle-sidebar");
  await app.waitFor("label:Show sidebar");
  await app.keyboard.press("mod+b");
  await app.waitFor("label:Hide sidebar");
});

test("shell: the menu shortcuts open the graph dialogs and change the size", async () => {
  const app = await start();
  await app.keyboard.press("mod+o");
  await app.waitFor("id:graph-form-open");
  await app.press("id:graph-cancel");
  await app.waitUntil(() => !app.shows("id:graph-form-open"));
  await app.keyboard.press("mod+n");
  await app.waitFor("id:graph-form-new");
  await app.press("id:graph-cancel");
  await app.waitUntil(() => !app.shows("id:graph-form-new"));
  // One step up, then back: a shortcut that fired twice would land on Extra large.
  await app.keyboard.press("mod+plus");
  await app.press("id:ui-size");
  await app.waitFor("id:menu-size-large");
  expect(String(app.accessibility("id:menu-size-large")?.checked ?? false)).toBe("true");
  await app.press("id:menu-size-default");
});

test("shell: Enter opens the path as typed, not the one checked before it", async () => {
  const app = await start();
  const path = graphPath(app);
  await app.press("id:welcome-open");
  await app.waitFor("id:graph-form-open");
  await app.type("id:graph-path-input", path);
  await app.waitFor("id:graph-check-ok");
  // Enter lands while the rest is typed, with the check on screen still behind. The first key goes in
  // before it: an Enter ahead of every key would rightly open the good path and close the dialog.
  await app.type("id:graph-path-input", "-");
  await Promise.all([app.type("id:graph-path-input", "no-such-graph"), app.keyboard.press("enter")]);
  await app.waitFor("id:graph-check-warning");
  expect(app.shows("id:graph-form-open")).toBe(true);
  // And a good path is opened without waiting to see that it is one.
  await app.clear("id:graph-path-input");
  await app.type("id:graph-path-input", path);
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.shows("id:graph-form-open"));
});
