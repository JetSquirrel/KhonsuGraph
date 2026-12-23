import { expect, open, test } from "nsh/test";
import { isSpec } from "./src/page";
import { cardValueSize, CARD_VALUE_MAX, CARD_VALUE_MIN, solve, TABS_HEIGHT } from "./src/page/layout";
import { diagnose } from "./src/page/Source";
import type { Block, Layout } from "./src/page/store";
import { call, toJson } from "./src/native";

// Run with ./test.sh: it gives the window settings and a graph of its own (three people, two companies).
const DESKTOP = { width: 1440, height: 900, platform: "macos" as const };

type App = Awaited<ReturnType<typeof open>>;

let copies = 0;

const read = async (path: string) => (await call<{ text: string }>("page.read", { path })).text;
const write = (path: string, text: string) => call("page.write", { path, text });

/**
 * The window with the spec `text` open as a page tab in front. The spec is a file of its own beside
 * the test graph, since the tests edit it and write comments next to it; it comes up as a tab the graph
 * remembers, the way a page left open comes back at the next launch.
 */
async function pageOf(text: string, ready: string | null): Promise<{ app: App; path: string }> {
  // The graph `test.sh` made is the one the settings say to reopen.
  const { lastOpened, configDir } = await call<{ lastOpened: string; configDir: string }>("settings.load");
  const path = `${configDir}/board-${copies++}.page`;
  await write(path, text);
  const tabs = JSON.stringify([{ language: "cypher", text: "MATCH (n) RETURN count(n)" }, { page: path }]);
  // The graph is remembered by the path it opened as, which on macOS is under /private.
  for (const graph of new Set([lastOpened, lastOpened.replace(/^\/var\//, "/private/var/"), lastOpened.replace(/^\/private\//, "/")])) {
    await call("settings.set", { key: `tabs:${graph}`, value: tabs });
  }
  const app = await open("./App.tsx", DESKTOP);
  await app.waitFor("id:tab-1");
  await app.press("id:tab-1");
  await app.waitFor("id:page");
  if (ready) await app.waitFor(ready);
  return { app, path };
}

/** The window with a copy of `tests/people.page` open in front, its first run landed. */
const page = async () => pageOf(await read("tests/people.page"), "id:page-value-people");

/** A page of `queries` (Cypher by name) and what its root is, as its file says it. */
const pageText = (queries: Record<string, string>, root: unknown, more: object = {}) =>
  JSON.stringify(
    { format: "khonsu-page", version: 1, ...more, queries: Object.fromEntries(Object.entries(queries).map(([name, cypher]) => [name, { cypher }])), root },
    null,
    2,
  ) + "\n";

/** Replaces the source editor's text, as selecting all and pasting does. */
async function retype(app: App, text: string) {
  await app.clear("id:page-source-editor");
  await app.paste("id:page-source-editor", { text });
  await app.waitUntil(() => app.value("id:page-source-editor") === text);
  await app.waitUntil(() => app.enabled("id:page-save"));
}

/** Turns to the source and waits for the file's text. */
async function showSource(app: App, holds: string) {
  await app.press("id:page-source");
  await app.waitFor("id:page-source-editor");
  await app.waitUntil(() => (app.value("id:page-source-editor") ?? "").includes(holds));
}

const block = (name: string, kind: string, more: Partial<Block> = {}): Block =>
  ({ name, kind, title: name, query: "", card: null, note: null, tone: null, text: null, failure: null, notice: null, only: [], items: [], ...more }) as Block;

test("page: a layout shares a row by size, stacks a column by what its blocks need, and fills what is left", () => {
  const leaf = (name: string, size?: Layout["size"]): Layout => ({ kind: "block", key: name, block: name, size });
  const blocks = [block("n", "card", { card: "3" }), block("map", "graph"), block("side", "table"), block("words", "text", { text: "One line." })];
  const root: Layout = {
    kind: "column",
    key: "0",
    children: [
      leaf("words"),
      { kind: "row", key: "0.1", children: [leaf("side", { px: 300 }), leaf("map", { weight: 2 }), leaf("n")] },
      { kind: "stack", key: "0.2", size: { px: 200 }, children: [leaf("map")] },
    ],
  };
  const page = solve(root, blocks, {}, 900, 1200);
  const [words, row, stack] = page.children;
  // Points first, then the rest by weight, 1 where none is given.
  expect(row.children.map((part) => part.width)).toEqual([300, 400, 200]);
  expect(stack.height).toBe(200);
  expect(stack.children[0].height).toBe(200 - TABS_HEIGHT);
  // The row holds a graph: it takes what the window has left. Words do not grow.
  expect(words.height + row.height + stack.height).toBe(1200);
  expect(solve(root, blocks, {}, 900, 2000).children[0].height).toBe(words.height);
  // A window too short for the page scrolls it rather than squeeze it.
  const short = solve(root, blocks, {}, 900, 100);
  expect(short.height).toBe(short.children.reduce((sum, part) => sum + part.height, 0));
  expect(short.height > 500).toBe(true);
  // Parts in points that overflow their row are scaled to fit it.
  const wide = solve({ kind: "row", key: "0", children: [leaf("side", { px: 900 }), leaf("map", { px: 900 })] }, blocks, {}, 600, 400);
  expect(wide.children.map((part) => part.width)).toEqual([300, 300]);
});

test("page: a card value shrinks to fit rather than clip", () => {
  // Room to spare, or no layout yet: full size.
  expect(cardValueSize("42", 300)).toBe(CARD_VALUE_MAX);
  expect(cardValueSize("11,439,704.50", null)).toBe(CARD_VALUE_MAX);
  // Thirteen characters in 150 points: smaller, and it fits.
  const size = cardValueSize("11,439,704.50", 150);
  expect(size < CARD_VALUE_MAX && 13 * 0.6 * size <= 150).toBe(true);
  // Never below the floor, however narrow.
  expect(cardValueSize("11,439,704.50", 20)).toBe(CARD_VALUE_MIN);
  expect(isSpec("/a/b.PAGE") && !isSpec("/a/b.csv")).toBe(true);
});

test("page: the source is checked as it is typed", () => {
  // Text that is not JSON is marked where it stops being so; a page that reads has nothing to mark.
  const broken = diagnose('{\n  "format": }');
  expect(broken.length).toBe(1);
  expect(broken[0].range.start).toEqual({ line: 1, column: 12 });
  expect(diagnose(pageText({ q: "MATCH (n) RETURN n" }, { type: "graph", query: "q" }))).toEqual([]);
  const missing = diagnose(pageText({}, { type: "card", query: "nope" }));
  expect(missing.length).toBe(1);
  expect(missing[0].message).toContain("nope");
});

test("page: a page opens as a tab and draws every kind of panel", async () => {
  const { app, path } = await page();
  expect(app.texts().some((t) => t.endsWith(path.split("/").pop()!))).toBe(true);
  // A text panel's heading and words, a card's first row, a table's rows.
  expect(app.shows("id:page-text-intro")).toBe(true);
  expect(app.shows("text:Pick a company to see who works there.")).toBe(true);
  expect(app.shows("id:page-card-people") && app.shows("text:3")).toBe(true);
  await app.waitFor("id:page-table-companies");
  expect(app.shows("text:Acme") && app.shows("text:Globex") && app.shows("text:1999")).toBe(true);
  await app.waitFor("text:Linus");
  expect(app.shows("text:Ada") && app.shows("text:Helsinki")).toBe(true);
  // The graph panel says what it draws; a block a filter names says a click filters.
  expect(app.shows("id:page-block-network")).toBe(true);
  expect(app.shows("id:page-info-network") && app.shows("id:page-info-companies")).toBe(true);
  expect(app.shows("id:page-info-staff")).toBe(false);
  expect(app.enabled("id:page-save")).toBe(false);
  expect(app.shows("id:page-picks") || app.shows("id:page-stale") || app.shows("id:page-conflict")).toBe(false);
});

test("page: a pick narrows the queries that read it, shows as a chip, and clears", async () => {
  const { app } = await page();
  await app.waitFor("text:Linus");
  // Globex: only Linus works there.
  await app.press("text:Globex");
  await app.waitFor("id:page-pick-company");
  expect(app.shows("text:company = Globex")).toBe(true);
  await app.waitUntil(() => !app.shows("text:Ada"));
  expect(app.shows("text:Linus")).toBe(true);
  // The picking block's own query is not narrowed.
  expect(app.shows("text:Acme")).toBe(true);
  // The query on the panel's back is the one that ran, pick applied.
  await app.press("id:page-sql-staff");
  await app.waitFor("id:page-sql-copy-staff");
  await app.press("id:page-sql-copy-staff");
  expect(app.clipboard()).toContain("c.name = 'Globex'");
  await app.press("id:page-sql-staff");
  // The chip clears its pick.
  await app.press("id:page-pick-company");
  await app.waitFor("text:Ada");
  expect(app.shows("id:page-pick-company")).toBe(false);
});

test("page: a panel turns over to its query, opens it in a query tab, and blows up to fill the window", async () => {
  const { app } = await page();
  // Enlarge a block, and put it back.
  await app.press("id:page-maximize-companies");
  await app.waitFor("id:page-maximized");
  expect(app.shows("text:Acme")).toBe(true);
  await app.press("id:page-maximize-companies");
  await app.waitUntil(() => !app.shows("id:page-maximized"));
  await app.waitFor("id:page-value-people");
  // The query on a panel's back opens in a query tab of its own, as it stands.
  await app.press("id:page-sql-people");
  await app.waitFor("id:page-sql-open-people");
  await app.press("id:page-sql-open-people");
  await app.waitFor("id:query-editor");
  await app.waitUntil(() => app.value("id:query-editor") === "MATCH (p:Person) RETURN count(p) AS people");
});

test("page: the source is edited and saved, and a spec that breaks keeps the last page up", async () => {
  const { app, path } = await page();
  const text = await read(path);
  await showSource(app, '"query": "people"');
  expect(app.shows("id:page-dirty")).toBe(false);

  // An edit marks the page and arms the save button; saving writes the file and re-runs.
  await retype(app, text.replace('"title": "People", "tone"', '"title": "Headcount", "tone"'));
  expect(app.shows("id:page-dirty")).toBe(true);
  await app.press("id:page-save");
  await app.waitUntil(() => !app.shows("id:page-dirty"));
  expect(await read(path)).toContain('"title": "Headcount"');
  await app.press("id:page-source");
  await app.waitFor("text:Headcount");

  // A save whose spec no longer validates keeps what was drawn, and says why above it.
  await showSource(app, "Headcount");
  await retype(app, (await read(path)).replace('"query": "people"', '"query": "nobody"'));
  await app.press("id:page-save");
  await app.waitFor("id:page-stale");
  expect(app.shows("text:Page not updated")).toBe(true);
  await app.press("id:page-source");
  await app.waitFor("id:page-value-people");
  expect(app.shows("text:Headcount")).toBe(true);
});

test("page: a file changed elsewhere reloads, unless there are unsaved edits", async () => {
  const { app, path } = await page();
  const text = await read(path);
  await write(path, text.replace('"title": "Companies"', '"title": "Employers"'));
  await app.waitFor("text:Employers", { timeout: 5000 });

  // With edits in the buffer, the change is a conflict said above the view, and the edits stay.
  await showSource(app, "Employers");
  await app.type("id:page-source-editor", " ");
  await app.waitUntil(() => app.enabled("id:page-save"));
  await write(path, text.replace('"title": "Companies"', '"title": "Firms"'));
  await app.waitFor("id:page-conflict", { timeout: 5000 });
  expect(app.value("id:page-source-editor")).toMatch(/^ \{|\n $/);
  expect(app.value("id:page-source-editor")).toContain("Employers");
  // Saving is the resolution: the buffer wins.
  await app.press("id:page-save");
  await app.waitUntil(() => !app.shows("id:page-conflict"));
  expect(await read(path)).toMatch(/^ \{|\n $/);
});

test("page: comments are posted, answered and resolved, and an agent's reply shows without a reload", async () => {
  const { app, path } = await page();
  await app.hover("id:page-block-staff");
  await app.press("id:page-comments-staff");
  await app.waitFor("id:page-comment-input");
  await app.type("id:page-comment-input", "Add the company column");
  await app.press("id:page-comment-post");
  await app.waitFor("text:Add the company column");
  expect(app.shows("text:You")).toBe(true);
  expect(app.value("id:page-comment-input")).toBe("");
  // The open thread is counted on the block's button.
  expect(app.accessibility("id:page-comments-staff") !== null && app.shows("text:1")).toBe(true);

  // The thread is in the comments file beside the spec; a reply answers the thread it was asked on.
  const file = `${path}.comments.json`;
  const id = JSON.parse(await read(file)).threads[0].id as string;
  await app.press(`id:page-comment-reply-${id}`);
  await app.waitFor("id:page-comment-reply-cancel");
  await app.type("id:page-comment-input", "And sort by it");
  await app.press("id:page-comment-post");
  await app.waitFor("text:And sort by it");
  const saved = JSON.parse(await read(file));
  expect(saved.threads.length).toBe(1);
  expect(saved.threads[0].comments.length).toBe(2);

  // An agent's reply, written to that file, shows by itself.
  saved.threads[0].comments.push({ author: "agent", name: "Claude", text: "Done: company added", at: "2026-10-10T14:03:00+08:00" });
  await write(file, JSON.stringify(saved));
  await app.waitFor("text:Done: company added", { timeout: 5000 });
  expect(app.shows("text:Claude") && app.shows("text:10-10 14:03")).toBe(true);

  await app.press(`id:page-comment-resolve-${id}`);
  await app.waitFor("text:Resolved");
  expect(JSON.parse(await read(file)).threads[0].resolved).toBe(true);
  await app.press("id:page-comment-cancel");
  await app.waitUntil(() => !app.shows("id:page-comment-input"));
});

test("page: a spec that does not load says why, and the source is still there to fix", async () => {
  const { app, path } = await pageOf(pageText({}, { type: "card", id: "p", query: "nope" }), "id:page-spec-failed");
  expect(app.shows("text:The page could not be loaded")).toBe(true);
  expect(app.texts().some((t) => t.includes("nope"))).toBe(true);
  await showSource(app, "nope");
  // Fixed and saved, it draws; with no blocks at all it says so.
  await retype(app, pageText({ q: "MATCH (c:Company) RETURN count(c) AS n" }, { type: "card", id: "p", query: "q" }));
  await app.press("id:page-save");
  await app.waitUntil(() => !app.shows("id:page-dirty"));
  await app.press("id:page-source");
  await app.waitFor("id:page-value-p");
  expect(app.shows("text:2")).toBe(true);
  await write(path, pageText({}, { type: "column", children: [] }));
  await app.waitFor("id:page-empty", { timeout: 5000 });
});

test("page: reload runs the queries again on the graph as it now is", async () => {
  const { app } = await pageOf(pageText({ q: "MATCH (p:Person) RETURN count(p) AS n" }, { type: "card", id: "p", query: "q", title: "Now" }), "id:page-value-p");
  expect(app.shows("text:3")).toBe(true);
  await call("query.run", { language: "cypher", text: "CREATE (:Person {name: 'Pagetest', city: 'Oslo', community: 9})", readOnly: false, keep: 0 });
  try {
    await app.press("id:page-reload");
    await app.waitFor("text:4", { timeout: 5000 });
  } finally {
    await call("query.run", { language: "cypher", text: "MATCH (p:Person {name: 'Pagetest'}) DELETE p", readOnly: false, keep: 0 });
  }
  await app.press("id:page-reload");
  await app.waitUntil(() => !app.shows("text:4"), { timeout: 5000 });
});

const LARGE = "1234567890123456789";

test("page: an integer a JavaScript number cannot hold keeps every digit, and a pick of it finds its rows", async () => {
  await call("query.run", { language: "cypher", text: `CREATE (:Account {uid: ${LARGE}, name: 'big'})`, readOnly: false, keep: 0 });
  try {
    const { rows } = await call<{ rows: unknown[][] }>("query.read", { language: "cypher", text: "MATCH (a:Account) RETURN a.uid AS uid" });
    expect(rows[0][0]).toBe(BigInt(LARGE));
    expect(toJson({ uid: rows[0][0], name: "x" })).toBe(`{"uid":${LARGE},"name":"x"}`);
    // What a graph panel does with a selected node: its properties go back to Rust as they came.
    const { app } = await pageOf(
      pageText(
        { accounts: "MATCH (a:Account) RETURN a.uid AS uid", picked: "MATCH (a:Account) WHERE $uid RETURN a.name AS name" },
        { type: "row", children: [{ type: "table", query: "accounts" }, { type: "table", query: "picked" }] },
        { filters: { uid: { on: "accounts", column: "uid", match: "a.uid" } } },
      ),
      "id:page-table-accounts",
    );
    await app.waitFor("text:big");
    await app.press(`text:${LARGE}`);
    await app.waitFor("id:page-pick-uid");
    expect(app.shows(`text:uid = ${LARGE}`)).toBe(true);
    await app.waitUntil(() => !app.shows("id:page-reloading"));
    expect(app.shows("text:big")).toBe(true);
  } finally {
    await call("query.run", { language: "cypher", text: "MATCH (a:Account) DELETE a", readOnly: false, keep: 0 });
  }
});

test("page: unsaved edits follow a page to another graph, and the last graph's results do not", async () => {
  const { lastOpened, configDir } = await call<{ lastOpened: string; configDir: string }>("settings.load");
  // Under the path it opens as, which on macOS is not the one it was made by.
  const other = (await call<{ path: string }>("graph.open", { path: `${configDir}/empty-${copies}`, create: true })).path;
  await call("graph.open", { path: lastOpened });
  const { app, path } = await pageOf(pageText({ q: "MATCH (p:Person) RETURN count(p) AS n" }, { type: "card", id: "p", query: "q" }), "id:page-value-p");
  expect(app.shows("text:3")).toBe(true);
  await call("settings.set", { key: `tabs:${other}`, value: JSON.stringify([{ language: "cypher", text: "RETURN 1" }, { page: path }]) });
  await showSource(app, "count(p)");
  await app.type("id:page-source-editor", " ");
  await app.waitUntil(() => app.enabled("id:page-save"));

  await app.press("id:open-menu");
  await app.waitFor("id:menu-open-graph");
  await app.press("id:menu-open-graph");
  await app.waitFor("id:graph-form-open");
  await app.type("id:graph-path-input", other);
  await app.waitFor("id:graph-check-ok");
  await app.press("id:graph-submit");
  await app.waitFor(`text:— ${other.split(/[\\/]/).pop()}`);
  await app.waitFor("id:tab-1");
  await app.press("id:tab-1");
  await app.waitFor("id:page-source-editor");
  expect(app.value("id:page-source-editor")).toMatch(/^ \{|\n $/);
  await app.press("id:page-source");
  await app.waitFor("id:page-value-p");
  expect(app.shows("text:3")).toBe(false);
  expect(app.shows("text:0")).toBe(true);
  // The next test starts from the graph every other one uses.
  await call("graph.open", { path: lastOpened });
});

test("page: a stack shows one part at a time, behind tabs", async () => {
  const { app } = await pageOf(
    pageText(
      { people: "MATCH (p:Person) RETURN count(p) AS n", firms: "MATCH (c:Company) RETURN count(c) AS n" },
      { type: "stack", children: [{ type: "card", query: "people", title: "People" }, { type: "card", query: "firms", title: "Firms" }] },
    ),
    "id:page-value-people",
  );
  expect(app.shows("id:page-value-firms")).toBe(false);
  await app.press("id:page-tab-0.1");
  await app.waitFor("id:page-value-firms");
  expect(app.shows("id:page-value-people")).toBe(false);
});

test("page: findings come from the report beside the page, open to their evidence, and say when the file was changed", async () => {
  const { configDir } = await call<{ configDir: string }>("settings.load");
  const report = await read("tests/infra.report.json");
  await write(`${configDir}/infra.report.json`, report);
  const all = JSON.parse(report).run.findings as { finding_id: string }[];
  const { app, path } = await pageOf(
    pageText(
      {},
      { type: "row", children: [{ type: "findings", title: "What breaks" }, { type: "steps", title: "Next", items: ["Ask the owner", "Check the replica"] }] },
      { title: "Case 7", report: "infra.report.json" },
    ),
    "id:page-findings-findings",
  );
  expect(app.shows("text:What breaks") && app.shows("id:page-title") && app.shows("text:Case 7")).toBe(true);
  expect(app.shows("text:Ask the owner") && app.shows("text:2.")).toBe(true);
  expect(app.shows("id:page-report-problems") || app.shows("id:page-report-error")).toBe(false);
  const first = all[0].finding_id;
  expect(app.shows(`id:page-finding-detail-${first}`)).toBe(false);
  await app.press(`id:page-finding-open-${first}`);
  await app.waitFor(`id:page-finding-detail-${first}`);
  expect(app.shows("text:Evidence")).toBe(true);

  // Changed by hand, it is still shown, and said not to be what was written.
  await write(`${configDir}/infra.report.json`, report.replace('"complete": true', '"complete": false').replace(/"question": "[^"]*"/, '"question": "Changed"'));
  await app.press("id:page-reload");
  await app.waitFor("id:page-report-problems", { timeout: 5000 });
  // A page that names findings shows those alone.
  await write(`${configDir}/infra.report.json`, report);
  await write(path, pageText({}, { type: "findings", only: [all[1].finding_id] }, { report: "infra.report.json" }));
  await app.waitUntil(() => !app.shows(`id:page-finding-${first}`), { timeout: 5000 });
  expect(app.shows(`id:page-finding-${all[1].finding_id}`)).toBe(true);
});
