import { expect, open, test } from "nsh/test";
import { fitColumnWidth, parseNumber, sortedRows } from "./src/workspace/grid";
import { highlight } from "./src/workspace/highlight";
import { call } from "./src/native";
import { closeGraph, graph, openGraph } from "./src/store/app";
import { addTab, tabs } from "./src/store/workspace";
import { changesSchema, defaultText, isPlan, isWork } from "./src/workspace/logic";

// Run with ./test.sh: it gives the window settings and a graph of its own.
const DESKTOP = { width: 1440, height: 900, platform: "macos" as const };

/** The window with the workspace in front: a label's sample query from the sidebar leaves the home page and runs. */
async function workspace() {
  const app = await open("./App.tsx", DESKTOP);
  await app.waitFor("id:label-Person-run");
  await app.press("id:label-Person-run");
  await app.waitFor("id:results-summary");
  return app;
}

/** A new, empty Cypher tab in front, from the tab bar's menu. */
async function newTab(app: Awaited<ReturnType<typeof open>>, item = "new-cypher") {
  await app.press("id:add-tab");
  await app.waitFor(`id:${item}`);
  await app.press(`id:${item}`);
  await app.waitUntil(() => app.value("id:query-editor") === "");
}

test("workspace: a new tab is not work until someone changes it", () => {
  expect(isWork("cypher", "")).toBe(false);
  expect(isWork("cypher", "  \n")).toBe(false);
  expect(isWork("cypher", defaultText("cypher"))).toBe(false);
  expect(isWork("sql", defaultText("sql"))).toBe(false);
  expect(isWork("cypher", "MATCH (n) RETURN n")).toBe(true);
  // The other language's starting text was written by someone.
  expect(isWork("sql", defaultText("cypher"))).toBe(true);
});

test("workspace: writes are recognised as whole words", () => {
  expect(changesSchema("MATCH (n) SET n.x = 1")).toBe(true);
  expect(changesSchema("create (:A)")).toBe(true);
  expect(changesSchema("MATCH (n:Settings) RETURN n.created_at")).toBe(false);
  expect(isPlan(["plan"], "  explain MATCH (n) RETURN n")).toBe(true);
  expect(isPlan(["plan"], "RETURN 1 AS plan")).toBe(false);
});

test("workspace: integers past 2^53 sort by value though a number cannot tell them apart", () => {
  const cells = [["9007199254740993"], ["9007199254740992"], ["5"]];
  expect(sortedRows(cells, 0, "ascending", true)).toEqual([2, 1, 0]);
  expect(sortedRows(cells, 0, "descending", true)).toEqual([0, 1, 2]);
});

test("workspace: a tab made while a graph's tabs are coming back joins them", async () => {
  const { lastOpened } = await call<{ lastOpened: string }>("settings.load");
  const key = `tabs:${(await call<{ path: string }>("graph.open", { path: lastOpened })).path}`;
  await call("settings.set", { key, value: JSON.stringify([{ language: "cypher", text: "RETURN 1" }, { language: "cypher", text: "RETURN 2" }]) });
  const opened = openGraph(lastOpened);
  while (graph() === null) await new Promise((resolve) => setTimeout(resolve, 0));
  addTab("cypher", "RETURN 3");
  await opened;
  await new Promise((resolve) => setTimeout(resolve, 100));
  const texts = () => tabs().map((tab) => (tab.kind === "query" ? tab.text() : tab.path));
  expect(texts()).toEqual(["RETURN 1", "RETURN 2", "RETURN 3"]);
  const saved = JSON.parse((await call<string>("settings.get", { key })) ?? "[]") as { text: string }[];
  expect(saved.map((tab) => tab.text)).toEqual(["RETURN 1", "RETURN 2", "RETURN 3"]);
  // Left as it was found: open, and with nothing in its tabs.
  await closeGraph();
  await call("settings.set", { key, value: "[]" });
  await call("graph.open", { path: lastOpened });
});

test("workspace: the grid sorts numbers by value with NULLs last, and fits columns within bounds", () => {
  const cells = [["10"], ["NULL"], ["9"], ["1,000"]];
  expect(sortedRows(cells, 0, "ascending", true)).toEqual([2, 0, 3, 1]);
  expect(sortedRows(cells, 0, "descending", true)).toEqual([3, 0, 2, 1]);
  expect(sortedRows(cells, 0, "ascending", false)).toEqual([3, 0, 2, 1]);
  expect(sortedRows(cells, 0, null, true)).toEqual([0, 1, 2, 3]);
  expect(parseNumber("1,234.5")).toBe(1234.5);
  expect(parseNumber("abc")).toBeNull();
  expect(fitColumnWidth("n", [["x"]], 0)).toBe(80);
  expect(fitColumnWidth("n", [["x".repeat(500)]], 0)).toBe(360);
  // A wide character takes two columns.
  expect(fitColumnWidth("n", [["图".repeat(10)]], 0)).toBe(fitColumnWidth("n", [["x".repeat(20)]], 0));
});

test("workspace: a query's text is colored by kind", () => {
  const marks = highlight("MATCH (n:Person) // people\nRETURN count(n), 'x', 42, $p", "cypher");
  const kinds = marks.map((m) => `${m.range.start.line}:${m.range.start.column}-${m.range.end.column} ${m.class}`);
  expect(kinds).toContain("0:0-5 text-syntax-keyword");
  expect(kinds).toContain("0:9-15 text-syntax-type");
  expect(kinds).toContain("0:17-26 text-syntax-comment italic");
  expect(kinds).toContain("1:7-12 text-syntax-function");
  expect(kinds).toContain("1:17-20 text-syntax-string");
  expect(kinds).toContain("1:22-24 text-syntax-number");
  expect(kinds).toContain("1:26-28 text-syntax-special");
});

/** How many tabs the bar holds. */
function tabCount(app: Awaited<ReturnType<typeof open>>) {
  let n = 0;
  while (app.count(`id:tab-${n}`) > 0) n++;
  return n;
}

// The tests share one settings directory, so tabs an earlier test left come back in the next: none of them
// counts on a tab's number.

test("workspace: a sample query from the sidebar opens a tab, runs, and shows rows and a graph", async () => {
  const app = await workspace();
  expect(app.shows("text:Query 1")).toBe(true);
  expect(app.shows("id:results-table")).toBe(true);
  // A node reads as a pattern in its cell.
  expect(app.shows("text:(:Person Ada #0)")).toBe(true);
  expect(app.texts().some((t) => /^\d+ rows$/.test(t))).toBe(true);
  expect(app.texts().some((t) => /^Last query .* 3 rows, 3 nodes/.test(t))).toBe(true);
  expect(app.enabled("id:view-graph")).toBe(true);
  expect(app.enabled("id:view-plan")).toBe(false);
  expect(app.texts().some((t) => t.startsWith("Graph · 3"))).toBe(true);
  await app.press("id:view-graph");
  await app.waitUntil(() => !app.shows("id:results-table"));
  await app.press("id:view-table");
  await app.waitFor("id:results-table");
  // A filter nothing matches says so, and offers the way back.
  await app.type("id:results-filter", "zzz-no-such-thing");
  await app.waitFor("id:clear-result-filter");
  expect(app.texts().some((t) => /^0 of \d+ loaded rows match$/.test(t))).toBe(true);
  await app.press("id:clear-result-filter");
  await app.waitFor("id:results-table");
});

test("workspace: mod+enter runs what was typed and leaves no newline behind", async () => {
  const app = await workspace();
  await newTab(app);
  expect(app.shows("text:Enter a query, or choose one from Schema or History in the sidebar")).toBe(true);
  expect(app.enabled("id:run-query")).toBe(false);
  await app.type("id:query-editor", "MATCH (c:Company) RETURN c.name AS company");
  await app.waitUntil(() => app.enabled("id:run-query"));
  await app.keyboard.press("mod+enter");
  await app.waitFor("text:2 rows");
  expect(app.value("id:query-editor")).toBe("MATCH (c:Company) RETURN c.name AS company");
  // Names, not nodes: nothing to draw.
  expect(app.enabled("id:view-graph")).toBe(false);
});

test("workspace: an error is shown as HawDB reported it, and explain shows the plan", async () => {
  const app = await workspace();
  await newTab(app);
  await app.type("id:query-editor", "MATCH (n RETURN n");
  await app.waitUntil(() => app.enabled("id:run-query"));
  await app.press("id:run-query");
  await app.waitFor("id:query-error");
  expect(app.texts().some((t) => /^Line \d+, column \d+$/.test(t))).toBe(true);
  await app.press("id:copy-query-error");
  expect(app.clipboard()).toContain(" — Line 1, column ");
  await app.clear("id:query-editor");
  await app.type("id:query-editor", "MATCH (n:Person) RETURN n.name");
  await app.waitUntil(() => app.enabled("id:explain-query"));
  await app.press("id:explain-query");
  await app.waitFor("id:plan");
  expect(app.enabled("id:view-plan")).toBe(true);
  expect(app.enabled("id:view-table")).toBe(false);
});

test("workspace: a Cypher tab in concepts mode reads the ontology's words, says what it ran, and refuses what the graph does not hold", async () => {
  const app = await workspace();
  await newTab(app);
  const text = "MATCH (p)-[:member_of]->(o:Organization) RETURN p.name AS person, o.name AS company ORDER BY person";
  await app.paste("id:query-editor", { text });
  await app.waitUntil(() => app.value("id:query-editor") === text && app.enabled("id:run-query"));
  // As written, the graph has no such label: nothing comes back, and nothing says why.
  await app.press("id:run-query");
  await app.waitFor("text:0 rows");
  expect(app.shows("id:results-semantic")).toBe(false);
  // In concepts mode it runs as this graph's labels and types.
  await app.press("id:query-semantic");
  await app.waitFor("text:Concepts mode: concepts and relationships become this graph's labels and types; the run only reads");
  await app.press("id:run-query");
  await app.waitFor("id:results-semantic");
  expect(app.shows("text:Ran as: Organization → Company · member_of → WORKS_AT")).toBe(true);
  expect(app.shows("text:Ada") && app.shows("text:Acme")).toBe(true);
  expect(app.value("id:query-editor")).toBe(text);
  // Explain plans the statement that would run.
  await app.press("id:explain-query");
  await app.waitFor("id:plan");
  // A concept nothing in the graph holds is refused, not answered with no rows.
  await app.clear("id:query-editor");
  await app.type("id:query-editor", "MATCH (l:Location) RETURN l");
  await app.press("id:run-query");
  await app.waitFor("id:query-error");
  expect(app.shows("text:the graph holds nothing of Location")).toBe(true);
  // SQL has no concepts mode.
  await newTab(app, "new-sql");
  expect(app.shows("id:query-semantic")).toBe(false);
});

test("workspace: tabs open and close, and the last query tab stays", async () => {
  const app = await workspace();
  const before = tabCount(app);
  await newTab(app, "new-sql");
  expect(tabCount(app)).toBe(before + 1);
  while (tabCount(app) > 1) {
    const n = tabCount(app);
    await app.press(`id:close-tab-${n - 1}`);
    await app.waitUntil(() => tabCount(app) === n - 1);
  }
  // One query tab left: nothing closes it.
  expect(app.count("id:close-tab-0")).toBe(0);
  expect(app.shows("id:query-editor")).toBe(true);
});

test("workspace: tabs are remembered under their graph and come back", async () => {
  const first = await workspace();
  await newTab(first);
  await first.type("id:query-editor", "MATCH (c:Company) RETURN c.name");
  const count = tabCount(first);
  // Typing is remembered a little later, not on every keystroke.
  await first.wait(900);
  first.dispose();
  const app = await open("./App.tsx", DESKTOP);
  // There is work to come back to, so the tabs are in front rather than the home page.
  await app.waitFor("id:query-editor");
  expect(tabCount(app)).toBe(count);
  await app.press(`id:tab-${count - 1}`);
  await app.waitUntil(() => app.value("id:query-editor") === "MATCH (c:Company) RETURN c.name");
  expect(app.shows("id:results-empty")).toBe(true);
});

test("workspace: the window closed on macOS comes back as it was, and its shortcuts still work", async () => {
  const app = await open("./App.tsx", DESKTOP);
  await app.waitFor("text:— people");
  await app.keyboard.press("mod+t");
  await app.waitFor("id:tab-0");
  const tabsBefore = app.count("id:tab-0") + app.count("id:tab-1") + app.count("id:tab-2");
  await app.window("main").pressClose();
  expect(app.windowIds()).toEqual([]);
  expect(app.quit()).toBe(false);
  await app.reopen();
  expect(app.windowIds()).toEqual(["main"]);
  await app.waitFor("text:— people");
  expect(app.count("id:tab-0") + app.count("id:tab-1") + app.count("id:tab-2")).toBe(tabsBefore);
  await app.keyboard.press("mod+t");
  await app.waitFor(`id:tab-${tabsBefore}`);
  // Bringing forward an open window changes nothing.
  await app.reopen();
  expect(app.windowIds()).toEqual(["main"]);
});
