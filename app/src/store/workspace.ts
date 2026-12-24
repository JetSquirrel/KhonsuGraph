/**
 * The workspace's tabs: queries (Cypher or SQL), each with its own results, and `.page` pages. They
 * belong to the open graph and are remembered under it between launches.
 *
 * Everything outside `src/workspace/` reaches the tabs through the functions here.
 */
import { batch, signal, type Signal } from "nsh";
import type { EditorRef } from "nsh/base";
import { pageSnapshot, savePage } from "../page";
import { tr, trf } from "../i18n";
import { call, callSync, NativeError, pickPath } from "../native";
import type { GraphInfo, Json, Language } from "../types";
import { changesSchema, defaultText, isPlan, isWork } from "../workspace/logic";
import * as results from "../workspace/results";
import { graph, lastQuery, onGraphChanged, opening, reloadLists, reloadSchema, setHome, showingHome, toast, toastError } from "./app";

export interface QueryTab {
  kind: "query";
  id: number;
  /** "Query N" in the tab bar: one past the highest open. */
  number: number;
  language: Language;
  text: Signal<string>;
  /**
   * Cypher in the ontology's words: a concept in place of a label, a relationship in place of a type,
   * rewritten for the open graph when it runs. Such a run only reads.
   */
  semantic: Signal<boolean>;
  /** What its last run gave, and the canvas that draws it. */
  results: results.Results;
  /** Its editor, once drawn: asked for the selection, and given the focus. */
  editor: EditorRef | null;
}

export interface PageTab {
  kind: "page";
  id: number;
  title: string;
  path: string;
}

export type WorkspaceTab = QueryTab | PageTab;

export const tabs = signal<WorkspaceTab[]>([]);
/** The index of the tab in front. */
export const active = signal(0);
/** A query of the active tab is running. */
export const running = signal(false);

export const activeTab = (): WorkspaceTab | undefined => tabs()[active()];

/** The graph the tabs belong to, and are remembered under: during a switch the store already names the next one. */
let tabsGraph: string | null = null;
let nextTabId = 1;
/** Counts the restores: one that was overtaken by the next graph gives up. */
let restores = 0;

// ---------------------------------------------------------------------------------------------------------
// Making tabs

function newQueryTab(language: Language, text: string, open: WorkspaceTab[], semantic = false): QueryTab {
  const number = open.reduce((highest, tab) => (tab.kind === "query" ? Math.max(highest, tab.number) : highest), 0) + 1;
  return { kind: "query", id: nextTabId++, number, language, text: signal(text), semantic: signal(semantic && language === "cypher"), results: results.createResults(), editor: null };
}

interface PageFile {
  /** The path, made absolute. */
  path: string;
  isFile: boolean;
  /** A file with the `.page` extension. */
  isSpec: boolean;
  title: string;
}

const pageFile = (path: string) => callSync<PageFile>("workspace.page", { path });

function newPageTab(file: PageFile): PageTab {
  return { kind: "page", id: nextTabId++, title: file.title, path: file.path };
}

// ---------------------------------------------------------------------------------------------------------
// Remembering tabs, per graph

/** A tab as remembered between launches: a query's text, or the path of a page spec. */
interface SavedTab {
  language?: Language;
  text?: string;
  semantic?: boolean;
  page?: string | null;
}

const tabsKey = (graphPath: string) => `tabs:${graphPath}`;

function tabsPayload(): { key: string; value: string } | null {
  if (tabsGraph === null) return null;
  const saved: SavedTab[] = tabs().map((tab) =>
    tab.kind === "query" ? { language: tab.language, text: tab.text(), ...(tab.semantic() ? { semantic: true } : {}) } : { language: "cypher", text: "", page: tab.path },
  );
  return { key: tabsKey(tabsGraph), value: JSON.stringify(saved) };
}

let rememberTimer: ReturnType<typeof setTimeout> | undefined;

function rememberTabs(): Promise<void> {
  clearTimeout(rememberTimer);
  rememberTimer = undefined;
  const payload = tabsPayload();
  if (!payload) return Promise.resolve();
  return call("settings.set", payload).then(
    () => {},
    (error) => console.warn("the tabs were not remembered:", error),
  );
}

/** Remembers the tabs a little later, so typing does not write the settings on every keystroke. */
function scheduleRememberTabs() {
  clearTimeout(rememberTimer);
  rememberTimer = setTimeout(() => void rememberTabs(), 500);
}

/** Reads `tab`'s Cypher in the ontology's words, or as written. */
export function setSemantic(tab: QueryTab, semantic: boolean) {
  tab.semantic.set(semantic && tab.language === "cypher");
  void rememberTabs();
}

/** The person typed in `tab`'s editor. */
export function editText(tab: QueryTab, value: string) {
  if (value === tab.text()) return;
  tab.text.set(value);
  scheduleRememberTabs();
}

const fileName = (path: string) => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? "";

/**
 * The open graph changed: bring back its tabs, or start one. The last graph's were remembered as they
 * changed and come back when it is opened again; a switch says so, since they leave the window.
 */
async function restoreTabs(next: GraphInfo | null) {
  const mine = ++restores;
  const previous = tabsGraph;
  if (previous !== null && next !== null && previous !== next.path) {
    const kept = tabs().filter((tab) => tab.kind === "page" || isWork(tab.language, tab.text())).length;
    if (kept > 0) toast(trf("workspace.tabs_kept", fileName(previous), kept));
  }
  // What was typed in the last half second belongs to the graph being left.
  const leaving = rememberTimer !== undefined ? rememberTabs() : Promise.resolve();
  batch(() => {
    tabs.set([]);
    active.set(0);
    running.set(false);
  });
  tabsGraph = next?.path ?? null;
  call("query.forget").catch(() => {});
  if (!next) return;
  await leaving;
  let saved: SavedTab[] = [];
  try {
    const stored = await call<string | null>("settings.get", { key: tabsKey(next.path) });
    const parsed: unknown = stored ? JSON.parse(stored) : [];
    if (Array.isArray(parsed)) saved = parsed.filter((tab) => tab && typeof tab === "object");
  } catch {
    // Nothing remembered that can be read: start afresh.
  }
  if (mine !== restores) return;
  const language = (tab: SavedTab): Language => (tab.language === "sql" ? "sql" : "cypher");
  // Nothing to come back to: start from what's in the graph.
  const home = !saved.some((tab) => tab.page != null || isWork(language(tab), tab.text ?? ""));
  const restored: WorkspaceTab[] = [];
  const gone: string[] = [];
  for (const tab of saved) {
    if (tab.page != null) {
      const file = pageFile(tab.page);
      if (file.isFile) restored.push(newPageTab(file));
      else gone.push(tab.page);
    } else {
      restored.push(newQueryTab(language(tab), tab.text ?? "", restored, tab.semantic === true));
    }
  }
  if (!restored.some((tab) => tab.kind === "query")) restored.unshift(newQueryTab("cypher", defaultText("cypher"), restored));
  batch(() => {
    setHome(home);
    tabs.set(restored);
    active.set(0);
  });
  // A remembered page that is gone is named rather than dropped silently.
  for (const path of gone) toast(trf("page.restore.gone_path", path));
  if (!home) focusActiveEditor();
}

/** The restore on its way, if any. A tab made during it would be lost, or saved in place of the graph's own. */
let restoring: Promise<void> | null = null;

/** Whether `action` has to wait for the graph's tabs; it then runs once they are back. */
function afterRestore(action: () => void): boolean {
  if (restoring === null) return false;
  void restoring.then(action);
  return true;
}

onGraphChanged((next) => {
  const mine = restoreTabs(next)
    .catch((error) => console.warn("the tabs were not restored:", error))
    .finally(() => {
      if (restoring === mine) restoring = null;
    });
  restoring = mine;
  return mine;
});

// ---------------------------------------------------------------------------------------------------------
// Moving between tabs

/** The tab whose editor takes the focus as soon as it is drawn. */
let focusWanted = 0;

/** Gives the keyboard to the active tab's editor: now, or when it is drawn. */
export function focusActiveEditor() {
  const tab = activeTab();
  if (tab?.kind !== "query") return;
  focusWanted = tab.id;
  // After the tab in front has been shown: a hidden editor does not take the focus.
  setTimeout(() => {
    if (focusWanted === tab.id && tab.editor) {
      focusWanted = 0;
      tab.editor.focus();
    }
  }, 0);
}

/** `tab`'s editor was drawn. */
export function editorMounted(tab: QueryTab, editor: EditorRef) {
  tab.editor = editor;
  if (focusWanted === tab.id && activeTab() === tab) {
    focusWanted = 0;
    editor.focus();
  }
}

/** A new query tab, in front. Nothing without an open graph. */
export function addTab(language: Language, text?: string, semantic = false): void {
  if (afterRestore(() => addTab(language, text, semantic))) return;
  if (graph() === null) return;
  batch(() => {
    setHome(false);
    const open = tabs();
    tabs.set([...open, newQueryTab(language, text ?? "", open, semantic)]);
    active.set(open.length);
  });
  void rememberTabs();
  focusActiveEditor();
}

/**
 * Puts `text` in the active tab when it is empty and of the same language, otherwise in a new tab; `run`
 * runs it. `semantic` says the text is in the ontology's words, and the tab reads it so.
 */
export function insertQuery(language: Language, text: string, run: boolean, semantic = false): void {
  if (afterRestore(() => insertQuery(language, text, run, semantic))) return;
  setHome(false);
  const tab = activeTab();
  if (tab?.kind === "query" && tab.language === language && tab.text().trim() === "") {
    batch(() => {
      tab.text.set(text);
      tab.semantic.set(semantic && language === "cypher");
    });
  } else addTab(language, text, semantic);
  void rememberTabs();
  if (run) runActive();
}

export function closeTab(id: number): void {
  const open = tabs();
  // The last query tab stays: a page alone has nowhere to send a query.
  const queries = open.filter((tab) => tab.kind === "query").length;
  const index = open.findIndex((tab) => tab.id === id);
  if (index < 0 || open.length <= 1 || (open[index].kind === "query" && queries <= 1)) return;
  const closed = open[index];
  const rest = open.filter((tab) => tab.id !== id);
  batch(() => {
    tabs.set(rest);
    if (active() >= rest.length || active() > index) active.set(Math.min(Math.max(active() - 1, 0), rest.length - 1));
  });
  if (closed.kind === "query") call("query.forget", { keep: closed.id }).catch(() => {});
  void rememberTabs();
  focusActiveEditor();
}

export function closeActiveTab(): void {
  const tab = activeTab();
  if (tab) closeTab(tab.id);
}

/** Brings the tab at `index` to the front; past the end means the last one. */
export function activateTab(index: number): void {
  const count = tabs().length;
  if (count === 0) return;
  batch(() => {
    setHome(false);
    active.set(Math.min(Math.max(index, 0), count - 1));
  });
  focusActiveEditor();
}

export function cycleTab(forward: boolean): void {
  const count = tabs().length;
  if (count === 0) return;
  activateTab(forward ? (active() + 1) % count : (active() + count - 1) % count);
}

// ---------------------------------------------------------------------------------------------------------
// Running

/** A run or an explain is on its way, from the moment it was asked for. */
let busy = false;

/** The editor's selection, or all of its text when nothing is selected. */
async function selectedOrAll(tab: QueryTab): Promise<string> {
  let selected = "";
  try {
    selected = (await tab.editor?.selectedText()) ?? "";
  } catch {
    // No editor to ask: the whole text.
  }
  return selected.trim() === "" ? tab.text() : selected;
}

function failure(error: unknown): results.QueryFailure {
  const native = error instanceof NativeError ? error : new NativeError(error);
  return { kind: native.kind, message: native.message, line: native.line, column: native.column };
}

/** Runs the active query tab (its selection, or all of it). */
export function runActive(): void {
  void runActiveAs(false);
}

/**
 * Runs it for a command (`khonsu open --run`): it may read, not write. The engine refuses a statement
 * that writes, and the person can still run it themselves.
 */
export function runActiveReadOnly(): void {
  void runActiveAs(true);
}

async function runActiveAs(readOnly: boolean) {
  if (busy || running() || opening()) return;
  // Whatever asked for this should see the result.
  setHome(false);
  const tab = activeTab();
  if (tab?.kind !== "query") return;
  busy = true;
  try {
    const text = await selectedOrAll(tab);
    if (text.trim() === "" || !tabs().includes(tab)) return;
    batch(() => {
      running.set(true);
      results.setQuery(tab.results, { language: tab.language, text: text.trim() });
      results.setRunning(tab.results);
    });
    let result: results.RanResult | null = null;
    let error: results.QueryFailure | null = null;
    try {
      result = await call<results.RanResult>("query.run", { language: tab.language, text, readOnly, semantic: tab.semantic(), keep: tab.id });
    } catch (raw) {
      error = failure(raw);
      if (readOnly && error.kind === "read_only") error.message = tr("query.command_writes");
    }
    // The graph changed while the query ran: its tabs are gone, and the result with them.
    if (!tabs().includes(tab)) return;
    batch(() => {
      running.set(false);
      if (result) {
        if (isPlan(result.columns, text)) {
          results.setPlan(tab.results, result.rows.map((row) => row[0]).filter((line): line is string => typeof line === "string").join("\n"));
        } else {
          results.setResult(tab.results, result);
        }
        lastQuery.set({ elapsedMs: result.elapsed_ms, rows: result.row_count, nodes: result.graph?.nodes.length ?? 0, edges: result.graph?.edges.length ?? 0 });
      } else if (error) {
        results.setError(tab.results, error);
        lastQuery.set(null);
      }
    });
    void reloadLists();
    if (changesSchema(text)) void reloadSchema();
  } finally {
    busy = false;
  }
}

export function explainActive(): void {
  void explain();
}

async function explain() {
  if (busy || running() || opening()) return;
  const tab = activeTab();
  if (tab?.kind !== "query") return;
  busy = true;
  try {
    const text = await selectedOrAll(tab);
    if (text.trim() === "" || !tabs().includes(tab)) return;
    batch(() => {
      running.set(true);
      results.setRunning(tab.results);
    });
    let plan: string | null = null;
    let error: results.QueryFailure | null = null;
    try {
      plan = await call<string>("query.explain", { language: tab.language, text, semantic: tab.semantic() });
    } catch (raw) {
      error = failure(raw);
    }
    if (!tabs().includes(tab)) return;
    batch(() => {
      running.set(false);
      if (plan !== null) results.setPlan(tab.results, plan);
      else if (error) results.setError(tab.results, error);
    });
  } finally {
    busy = false;
  }
}

// ---------------------------------------------------------------------------------------------------------
// Pages

const sameFile = (a: string, b: string) => a === b || callSync<boolean>("workspace.sameFile", { a, b });

/** Opens the `.page` file at `path` as a tab, or brings its tab to the front. */
export function openPage(path: string): void {
  // A graph opened just before, by `khonsu open GRAPH PAGE` or at startup, is still opening: wait for
  // it, or the page would be dropped for want of a graph that is about to be there.
  if (opening()) {
    setTimeout(() => openPage(path), 100);
    return;
  }
  if (graph() === null) {
    toastError(tr("page.needs_graph"));
    return;
  }
  const file = pageFile(path);
  const open = tabs();
  const index = open.findIndex((tab) => tab.kind === "page" && sameFile(tab.path, file.path));
  if (index >= 0) {
    activateTab(index);
    return;
  }
  batch(() => {
    setHome(false);
    tabs.set([...open, newPageTab(file)]);
    active.set(open.length);
  });
  void rememberTabs();
}

/** Asks for a `.page` file and opens it. */
export function pickPageFile(): void {
  void pickPath("file", tr("page.picker.prompt")).then(
    (path) => {
      if (path === null) return;
      if (pageFile(path).isSpec) openPage(path);
      else toast(trf("page.picker.not_a_spec", path));
    },
    (error) => toastError(error instanceof Error ? error.message : String(error)),
  );
}

export function saveActivePage(): void {
  const tab = activeTab();
  if (tab?.kind !== "page") return;
  try {
    savePage(tab.path);
  } catch (error) {
    toastError(error instanceof Error ? error.message : String(error));
  }
}

/** A new tab with a saved investigation's query in its editor, not run, and the reopened walk on its canvas. */
export function showInvestigation(saved: Json, reopened: Json): void {
  if (graph() === null) return;
  const query = saved && typeof saved === "object" && !Array.isArray(saved) ? saved.query : null;
  const stored = query && typeof query === "object" && !Array.isArray(query) ? query : null;
  addTab(stored?.language === "sql" ? "sql" : "cypher", typeof stored?.text === "string" ? stored.text : "");
  const tab = tabs().at(-1);
  if (tab?.kind === "query") results.showInvestigation(tab.results, saved, reopened);
}

/**
 * What the tabs show, for `khonsu open --state`: `{tabs: [...], active}`. `only` keeps the tab showing that
 * file; `activeOnly` the one in front.
 */
export function snapshot(only?: string, activeOnly?: boolean): { tabs: Json[]; [key: string]: Json } {
  const front = active();
  const shown: Json[] = [];
  tabs().forEach((tab, index) => {
    if (activeOnly && index !== front) return;
    if (only !== undefined && !(tab.kind === "page" && sameFile(tab.path, only))) return;
    shown.push(
      tab.kind === "query"
        ? { kind: "query", active: index === front, language: tab.language, text: tab.text(), result: results.summary(tab.results) }
        : { kind: "page", active: index === front, path: tab.path, page: pageSnapshot(tab.path) },
    );
  });
  return { home: showingHome(), tabs: shown };
}
