/**
 * One open page's state, by its path: the run that produced its panels, its
 * source as last read and as edited, and the review threads on its blocks.
 *
 * A store outlives its view being hidden, so a half-written edit and a canvas's layout are still
 * there when the tab comes back.
 */
import { batch, signal, type Signal } from "nsh";
import { createGraphCanvas, type GraphCanvas } from "../canvas";
import { trf } from "../i18n";
import { call, callSync, NativeError } from "../native";
import type { GraphData, Json, Language } from "../types";

/** Something Rust leaves the window to say: a key of the string table with what fills it, or plain words. */
export interface Words {
  key?: string;
  args?: string[];
  text?: string;
}

/** `words` in the current language. */
export const say = (words: Words | null | undefined): string | null =>
  words == null ? null : words.key !== undefined ? trf(words.key, ...(words.args ?? [])) : (words.text ?? "");

/** What one block draws, as `page.load` prepared it. */
export interface Block {
  /** The block's id, unique on its page: what everything about a block is kept under. */
  name: string;
  title: string;
  kind: string;
  query: string;
  card: string | null;
  note: string | null;
  tone: string | null;
  text: string | null;
  hasGraph: boolean;
  graphRowsCut: number | null;
  caption: string | null;
  group: string | null;
  labels: string | null;
  highlight: string | null;
  style: { color: string | null; colors: [string, string][]; size: string | null };
  /** The findings a `findings` block shows, by ID; none named shows every one. */
  only: string[];
  /** What a `steps` block lists. */
  items: string[];
  notice: Words | null;
  failure: Words | null;
}

/** One part of a page's layout, as the page says it: a container and what it holds, or a block by its id. */
export interface Layout {
  kind: "row" | "column" | "stack" | "block";
  key: string;
  block?: string;
  title?: string;
  size?: { px?: number; weight?: number };
  children?: Layout[];
}

/** One finding of an investigation report (`khonsu_page::report`). */
export interface Finding {
  id: string;
  class: "observation" | "derived";
  name: string;
  summary: string;
  rule: string;
  verdict: string | null;
  values: [string, string][];
  hops: string[];
  confidence: string | null;
  conditions: { statement: string; status: string; detail: string }[];
  unknowns: string[];
  assumptions: string[];
  evidence: { id: string; types: string; source: string | null; properties: [string, string][] }[];
}

export interface Report {
  name: string;
  question: string;
  claim: string;
  createdAt: string;
  complete: boolean;
  gaps: string[];
  /** Why the file does not hold together: it was changed after it was written. */
  problems: string[];
  truncated: number;
  findings: Finding[];
}

/** The report a page names, or why it does not read; `null` when it names none. */
export type ReportRead = { shown: Report } | { error: string } | null;

export interface Column {
  name: string;
  kind: "numeric" | "text" | "boolean" | "temporal" | "other";
}

/** One query's result. Its `id` is new each time the query runs: the same id is the very same result. */
export interface Result {
  id: number;
  columns: Column[];
  rows: string[][];
  truncated: boolean;
  graph?: GraphData | null;
}

export interface SpecInfo {
  title: string | null;
  /** The zone its times are shown in, as said to the reader; `null` when it sets none. */
  timezone: string | null;
  queries: { name: string; language: Language; text: string }[];
  filters: { name: string; block: string; column: string; multiple: boolean }[];
}

/** What a filter has picked. */
export interface Pick {
  column: string;
  expr: string | null;
  values: Json[];
  /** The values as a chip shows them. */
  text?: string[];
}

export interface Comment {
  author: "user" | "agent";
  name?: string;
  text: string;
  at: string;
}

export interface Thread {
  id: string;
  block: string;
  resolved: boolean;
  comments: Comment[];
}

interface RunReply {
  specError: string | null;
  spec?: SpecInfo;
  root?: Layout | null;
  blocks?: Block[];
  report?: ReportRead;
  results?: Record<string, Result>;
  commentsFile?: string;
}

export type TableSort = { key: string; direction?: "ascending" | "descending" } | null;

/** A table block's own state: how it is sorted and which row of its result is selected. */
export interface TableState {
  resultId: number;
  sort: Signal<TableSort>;
  selected: Signal<number | null>;
}

/** A block's comment being written: kept while its card is closed, so a half-written comment survives. */
export interface Draft {
  text: Signal<string>;
  /** The thread the box answers; none starts a new one. */
  replying: Signal<string | null>;
}

interface GraphPanel {
  canvas: GraphCanvas;
  /** The result it shows, so a re-run that returned the same graph keeps the layout. */
  shown: number | null;
}

type Source = { text: string } | { error: string };

export type PageStore = ReturnType<typeof createStore>;

const stores = new Map<string, PageStore>();

/** The store of the page at `path`, made on first use. */
export function storeFor(path: string): PageStore {
  let store = stores.get(path);
  if (!store) stores.set(path, (store = createStore(path)));
  return store;
}

/** The store of `path` if it is open. */
export const openStore = (path: string): PageStore | undefined => stores.get(path);

function createStore(path: string) {
  const running = signal(false);
  /** Why nothing can be drawn: the spec did not read, parse or validate, and no earlier one still draws. */
  const specError = signal<string | null>(null);
  /** Why what is shown is out of date, while an earlier run still draws. */
  const staleReason = signal<string | null>(null);
  const blocks = signal<Block[]>([]);
  /** How the page lays its blocks out. */
  const root = signal<Layout | null>(null);
  const report = signal<ReportRead>(null);
  /** The tab each stack shows, by the stack's key. */
  const tabs = signal<Record<string, number>>({});
  const results = signal<Record<string, Result>>({});
  const spec = signal<SpecInfo | null>(null);
  /** The first run has landed: a spec with no blocks is then the empty state, not still loading. */
  const loaded = signal(false);

  const showingSource = signal(false);
  /** The spec text as last read from (or written to) disk, or why it could not be read. */
  const source = signal<Source | null>(null);
  /** What the editor holds. */
  const buffer = signal("");
  /** The file changed on disk while the buffer held unsaved edits. */
  const conflict = signal(false);

  /** The blocks turned over to show their query, and the one blown up to fill the window. */
  const sqlShown = signal<ReadonlySet<string>>(new Set());
  const maximized = signal<string | null>(null);

  const threads = signal<Record<string, Thread[]>>({});
  const commentsError = signal<string | null>(null);
  /** The block whose comment card is open. */
  const commentOpen = signal<string | null>(null);
  const commentsFile = signal<string | null>(null);

  const tables = new Map<string, TableState>();
  const canvases = new Map<string, GraphPanel>();
  /** Bumped when a canvas is made or dropped, so a panel waiting for its canvas draws it. */
  const canvasesChanged = signal(0);
  const drafts = new Map<string, Draft>();

  /** The file's stamp as last written by us or reloaded, so our own save does not come back as a change. */
  let knownStamp = JSON.stringify(callSync("page.stamp", { path }));
  let reloadPending = false;
  let views = 0;
  let timer: ReturnType<typeof setInterval> | undefined;
  let closed = false;
  /** Its last view went while the buffer held edits: only those are kept, and the next view runs it afresh. */
  let suspended = false;
  /** Counts the times it was suspended: a run begun before is of a graph that may no longer be open. */
  let era = 0;

  const isDirty = () => {
    const read = source();
    return read !== null && "text" in read && buffer() !== read.text;
  };

  /** The graph a `graph` block draws, when its query ran and returned one. */
  const graphOf = (block: Block): GraphData | null =>
    block.kind === "graph" && block.hasGraph && !block.failure ? (results()[block.query]?.graph ?? null) : null;

  const tableOf = (block: Block): TableState | null => {
    const result = results()[block.query];
    if (!result) return null;
    let state = tables.get(block.name);
    // A table whose query came back as the very same result keeps its sort and its selected row.
    if (!state || state.resultId !== result.id) {
      state = { resultId: result.id, sort: signal<TableSort>(null), selected: signal<number | null>(null) };
      tables.set(block.name, state);
    }
    return state;
  };

  const draftOf = (block: string): Draft => {
    let draft = drafts.get(block);
    if (!draft) drafts.set(block, (draft = { text: signal(""), replying: signal<string | null>(null) }));
    return draft;
  };

  const canvasOf = (block: string): GraphCanvas | null => {
    canvasesChanged();
    return canvases.get(block)?.canvas ?? null;
  };

  /** Makes, feeds and drops the graph panels' canvases after a run. */
  function syncCanvases() {
    const live = new Set(blocks().map((p) => p.name));
    for (const [name, panel] of canvases) {
      if (!live.has(name)) canvases.delete(name);
    }
    for (const block of blocks()) {
      const data = graphOf(block);
      const result = results()[block.query];
      if (!data || !result || (data.nodes.length === 0 && data.edges.length === 0)) continue;
      let panel = canvases.get(block.name);
      if (!panel) {
        canvases.set(block.name, (panel = { canvas: createGraphCanvas(), shown: null }));
      }
      if (panel.shown !== result.id) {
        panel.shown = result.id;
        const enlarged = maximized() === block.name;
        panel.canvas.configure(block.caption, block.group, true);
        panel.canvas.setStyle(block.style);
        panel.canvas.setLook(block.labels, block.highlight);
        panel.canvas.setCompact(!enlarged);
        panel.canvas.setData(data);
      }
    }
    canvasesChanged.update((n) => n + 1);
  }

  // -------------------------------------------------------------------------------------------------
  // Running

  /**
   * Re-read the spec and re-run every query: the toolbar's reload. A run in flight wins; a second request
   * while it runs would only redo it.
   */
  function reload() {
    if (running()) return;
    reloadNow();
  }

  /**
   * The graph, or the spec file, changed under the page: re-run everything, now or, with a run in
   * flight that read them as they were, as soon as it lands.
   */
  function graphWritten() {
    if (running()) reloadPending = true;
    else reloadNow();
  }

  function reloadNow() {
    // The source view shows the file as it is now, not as it was when toggled open — but a dirty buffer
    // is the person's work, and a reload is no reason to lose it.
    if (showingSource() && !isDirty()) void readSource();
    void startRun();
  }

  async function startRun() {
    const mine = era;
    running.set(true);
    let run: RunReply;
    try {
      run = await call<RunReply>("page.load", { path });
    } catch (error) {
      run = { specError: error instanceof Error ? error.message : String(error) };
    }
    if (closed || mine !== era) return;
    batch(() => {
      running.set(false);
      loaded.set(true);
      if (run.specError != null && blocks().length > 0) {
        // A reload that failed never replaces a working page: the previous one stays up and the
        // reason appears above it — the difference between a typo while editing and losing the
        // page to it.
        staleReason.set(run.specError);
      } else {
        specError.set(run.specError ?? null);
        staleReason.set(null);
        const shown = run.blocks ?? [];
        const live = new Set(shown.map((p) => p.name));
        for (const name of [...tables.keys()]) if (!live.has(name)) tables.delete(name);
        for (const name of [...drafts.keys()]) if (!live.has(name)) drafts.delete(name);
        sqlShown.set(new Set([...sqlShown()].filter((name) => live.has(name))));
        blocks.set(shown);
        root.set(run.root ?? null);
        report.set(run.report ?? null);
        results.set(run.results ?? {});
        spec.set(run.spec ?? null);
        if (run.commentsFile) commentsFile.set(run.commentsFile);
        syncCanvases();
      }
    });
    if (reloadPending) {
      reloadPending = false;
      reloadNow();
    }
  }

  // -------------------------------------------------------------------------------------------------
  // Source

  /** Read the spec file for the source view; a failure is kept as the message the view shows instead. */
  async function readSource() {
    let read: Source;
    try {
      read = { text: (await call<{ text: string }>("page.read", { path })).text };
    } catch (error) {
      read = { error: trf("page.source.unreadable", path, error instanceof Error ? error.message : String(error)) };
    }
    if (closed) return;
    // Edits made while the file was being read are the person's: they stay.
    const keep = isDirty();
    batch(() => {
      source.set(read);
      if ("text" in read && !keep) buffer.set(read.text);
    });
  }

  /**
   * Swap the body between the blocks and the spec's source. Opening the source re-reads the file — unless
   * the buffer holds unsaved edits, which a view switch must never throw away.
   */
  function toggleSource() {
    const next = !showingSource();
    showingSource.set(next);
    if (next && !isDirty()) void readSource();
  }

  /**
   * Write the editor's text back to the spec file and reload. A save whose spec no longer validates keeps
   * the last working page up, per the reload rule. Rejects with why the write itself failed.
   */
  async function save() {
    const read = source();
    if (read === null || !("text" in read)) return;
    const text = buffer();
    let written: { stamp: Json };
    try {
      written = await call<{ stamp: Json }>("page.write", { path, text });
    } catch (error) {
      throw new Error(trf("page.save_failed", path, error instanceof Error ? error.message : String(error)));
    }
    knownStamp = JSON.stringify(written.stamp);
    batch(() => {
      source.set({ text });
      conflict.set(false);
    });
    reload();
  }

  /** The file moved on disk. A clean buffer just follows it; a dirty one is told about the conflict and keeps its edits. */
  function externalChanged(stamp: Json) {
    const next = JSON.stringify(stamp);
    // Our own save, coming back around the poll.
    if (next === knownStamp) return;
    knownStamp = next;
    if (isDirty()) {
      conflict.set(true);
      return;
    }
    conflict.set(false);
    void readSource();
    // Not `reload`, which a run in flight wins: that run read the file as it was, and a second write
    // would otherwise never be shown.
    graphWritten();
  }

  // -------------------------------------------------------------------------------------------------
  // Comments

  function commentsLanded(reply: { file: string; byBlock: Record<string, Thread[]> }) {
    batch(() => {
      threads.set(reply.byBlock);
      commentsFile.set(reply.file);
      commentsError.set(null);
    });
  }

  const commentsFailed = (error: unknown) => commentsError.set(error instanceof Error ? error.message : String(error));

  /** Re-read the comments file. A file that does not read keeps the threads last shown, and says why on the cards. */
  async function loadComments() {
    try {
      commentsLanded(await call("page.comments", { path }));
    } catch (error) {
      commentsFailed(error);
    }
  }

  /** Post a comment on `block`: a reply to `replying`, or a new thread. Whether it was written. */
  async function postComment(block: string, replying: string | null, text: string): Promise<boolean> {
    try {
      commentsLanded(await call("page.comment", { path, block, replying, text }));
      return true;
    } catch (error) {
      commentsFailed(error);
      return false;
    }
  }

  async function setResolved(id: string, resolved: boolean) {
    try {
      commentsLanded(await call("page.resolve", { path, id, resolved }));
    } catch (error) {
      commentsFailed(error);
    }
  }

  const threadsOn = (block: string): Thread[] => threads()[block] ?? [];
  /** How many unresolved threads a block has. */
  const openOn = (block: string) => threadsOn(block).filter((t) => !t.resolved).length;

  // -------------------------------------------------------------------------------------------------
  // Layout state

  /** Enlarge block `name`, or none. An enlarged graph panel has room for the inspector its grid cell leaves out. */
  function setMaximized(name: string | null) {
    for (const [block, panel] of canvases) panel.canvas.setCompact(name !== block);
    maximized.set(name);
  }

  const toggleMaximized = (name: string) => setMaximized(maximized() === name ? null : name);

  function toggleSql(name: string) {
    const next = new Set(sqlShown());
    if (!next.delete(name)) next.add(name);
    sqlShown.set(next);
  }

  // -------------------------------------------------------------------------------------------------
  // Lifetime

  /** A view of this page mounted: its files are watched while one is. */
  function attach() {
    views += 1;
    if (timer !== undefined) return;
    if (suspended) {
      suspended = false;
      // Nobody watched the file meanwhile: a change to it is a conflict with the edits.
      externalChanged(callSync("page.stamp", { path }));
      void loadComments();
      if (!running()) reloadNow();
    }
    const { interval } = callSync<{ interval: number }>("page.watching");
    timer = setInterval(() => {
      let polled: { spec: Json; comments: boolean };
      try {
        polled = callSync("page.poll", { path });
      } catch {
        return;
      }
      // The comments file is followed too, so an agent's reply shows on its block without a reload.
      if (polled.comments) void loadComments();
      if (polled.spec !== null) externalChanged(polled.spec);
    }, interval);
  }

  /**
   * A view unmounted. With none left the watching stops, and the store goes too, unless the buffer holds
   * unsaved edits: those stay for the tab coming back. What the queries gave does not, since the tab may
   * come back on another graph.
   */
  function detach() {
    views = Math.max(0, views - 1);
    if (views > 0) return;
    clearInterval(timer);
    timer = undefined;
    if (isDirty()) suspend();
    else {
      closed = true;
      stores.delete(path);
    }
    void call("page.close", { path }).catch(() => {});
  }

  /** Forgets everything that came from the graph. */
  function suspend() {
    suspended = true;
    era += 1;
    reloadPending = false;
    canvases.clear();
    tables.clear();
    batch(() => {
      running.set(false);
      loaded.set(false);
      specError.set(null);
      staleReason.set(null);
      blocks.set([]);
      root.set(null);
      report.set(null);
      results.set({});
      spec.set(null);
      maximized.set(null);
      canvasesChanged.update((n) => n + 1);
    });
  }

  /**
   * What the tab shows, for `khonsu open --state`: each block and whether it drew.
   */
  function summary(): Json {
    return {
      running: running(),
      error: specError(),
      stale: staleReason(),
      blocks: blocks().map((block) => ({
        name: block.name,
        type: block.kind,
        title: block.title,
        query: block.query,
        failure: say(block.failure),
        rows: results()[block.query]?.rows.length ?? null,
        open_comments: openOn(block.name),
      })),
      comments_file: commentsFile(),
    };
  }

  void loadComments();
  reload();

  return {
    path,
    running,
    specError,
    staleReason,
    blocks,
    root,
    report,
    tabs,
    results,
    spec,
    loaded,
    showingSource,
    source,
    buffer,
    conflict,
    sqlShown,
    maximized,
    commentsError,
    commentOpen,
    isDirty,
    graphOf,
    tableOf,
    draftOf,
    canvasOf,
    reload,
    graphWritten,
    toggleSource,
    save,
    loadComments,
    postComment,
    setResolved,
    threadsOn,
    openOn,
    setMaximized,
    toggleMaximized,
    toggleSql,
    attach,
    detach,
    summary,
  };
}

/** The words of an error a call rejected with. */
export const errorText = (error: unknown): string => (error instanceof NativeError || error instanceof Error ? error.message : String(error));
