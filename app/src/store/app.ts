/**
 * The window's shared state: which graph is open, its schema, its data sources and query history, and
 * what the window says in passing (toasts). One store for the one window; views read its signals.
 */
import { batch, setColorScheme, signal } from "nsh";
import { call, NativeError } from "../native";
import { tr, trf } from "../i18n";
import { forgetLabels, registerLabels } from "../canvas/palette";
import type { GraphInfo, GraphSchema, HistoryEntry, Ontology, QueryStats, Source } from "../types";

// ---------------------------------------------------------------------------------------------------------
// State

/** The open graph, if any. */
export const graph = signal<GraphInfo | null>(null);
export const schema = signal<GraphSchema | null>(null);
export const schemaError = signal<string | null>(null);
/** What the open graph's labels and types mean by the ontology library; `null` until read, or when it cannot be. */
export const ontology = signal<Ontology | null>(null);
/** The open graph's data sources. */
export const sources = signal<Source[]>([]);
/** The open graph's query history, most recent first. */
export const history = signal<HistoryEntry[]>([]);
/** Graphs opened before, most recent first. */
export const recent = signal<string[]>([]);
export const lastQuery = signal<QueryStats | null>(null);
/** The name of the source being synced, if any. */
export const syncing = signal<string | null>(null);
/** A graph is being opened: only one opens at a time. */
export const opening = signal(false);
export const sidebarCollapsed = signal(false);
/** Counts the syncs that wrote to the open graph: whatever shows its records reads them again when it changes. */
export const graphWritten = signal(0);
/** KhonsuGraph's settings directory, for what the window says about where things are kept. */
export const configDir = signal("");

// The home page instead of the tabs, which stay as they are behind it.
const home = signal(true);

export const readOnly = () => graph()?.readOnly ?? false;
/** With no graph open there are no tabs, so home is all there is. */
export const showingHome = () => home() || graph() === null;
export const setHome = (on: boolean) => home.set(on);
export const toggleSidebar = () => sidebarCollapsed.update((on) => !on);

// ---------------------------------------------------------------------------------------------------------
// Appearance

export type ThemeMode = "light" | "dark";
export const themeMode = signal<ThemeMode>("dark");

export function setThemeMode(mode: ThemeMode, remember = true) {
  themeMode.set(mode);
  setColorScheme(mode);
  if (remember) call("settings.set", { key: "theme", value: mode }).catch(() => {});
}

// ---------------------------------------------------------------------------------------------------------
// Toasts

export interface ToastAction {
  label: string;
  onPress: () => void;
}

export interface Toast {
  id: number;
  kind: "info" | "success" | "warning" | "error";
  title?: string;
  message: string;
  action?: ToastAction;
}

export const toasts = signal<Toast[]>([]);
let nextToast = 1;

/** Says `message` in a corner of the window. An error stays until dismissed; the others leave on their own. */
export function toast(message: string, options: { kind?: Toast["kind"]; title?: string; action?: ToastAction; sticky?: boolean } = {}): number {
  const id = nextToast++;
  const kind = options.kind ?? "info";
  toasts.update((list) => [...list, { id, kind, title: options.title, message, action: options.action }]);
  if (!(options.sticky ?? kind === "error")) setTimeout(() => dismissToast(id), 5000);
  return id;
}

export const toastError = (message: string, title?: string) => toast(message, { kind: "error", title });
export const dismissToast = (id: number) => toasts.update((list) => list.filter((t) => t.id !== id));

// ---------------------------------------------------------------------------------------------------------
// Opening and closing graphs

/**
 * Runs when the open graph changed (or closed): the workspace restores that graph's tabs. Opening a graph
 * is not over until what a listener returns is done.
 */
type GraphListener = (graph: GraphInfo | null) => void | Promise<void>;
const graphListeners = new Set<GraphListener>();
export function onGraphChanged(listener: GraphListener): () => void {
  graphListeners.add(listener);
  return () => graphListeners.delete(listener);
}

/** What a graph written by an older HawDB is offered (the sources area sets it: rebuild from its data sources). */
export const hooks: { offerRebuild?: (path: string) => void } = {};

async function setGraph(next: GraphInfo | null): Promise<void> {
  // Label colours belong to a graph: the next one numbers its labels afresh.
  forgetLabels();
  batch(() => {
    graph.set(next);
    schema.set(null);
    schemaError.set(null);
    ontology.set(null);
    lastQuery.set(null);
  });
  void reloadLists();
  const done = await Promise.allSettled([...graphListeners].map(async (listener) => listener(next)));
  for (const outcome of done) if (outcome.status === "rejected") console.warn("the window did not follow the graph:", outcome.reason);
}

/** How opening a graph went wrong, said for a person. */
export function openErrorMessage(error: NativeError): string {
  const path = String(error.detail.path ?? "");
  let message: string;
  switch (error.kind) {
    case "locked":
      message = trf("notify.open.locked", error.message);
      break;
    case "not_a_graph":
      message = trf("notify.open.not_a_graph", path);
      break;
    case "not_empty":
      message = trf("notify.open.not_empty", path);
      break;
    case "engine":
      // The engine's words are kept for a bug report, after what they mean.
      message = error.detail.hint ? trf("notify.open.failed", error.message) : trf("notify.open.unreadable", String(error.detail.engine ?? error.message));
      break;
    default:
      message = trf("notify.open.failed", error.message);
  }
  return error.detail.hint ? `${message}\n${error.detail.hint}` : message;
}

/**
 * Opens (or with `create`, creates) the graph at `path`, then loads its schema. Resolves `true` once it is
 * open. A failure is said in a toast unless `quiet`, in which case it is thrown for the caller to say.
 * Ignored (`false`) while another open is running.
 */
export async function openGraph(path: string, options: { create?: boolean; readOnly?: boolean; quiet?: boolean } = {}): Promise<boolean> {
  if (opening()) return false;
  opening.set(true);
  try {
    const info = await call<GraphInfo>("graph.open", { path, create: options.create ?? false, readOnly: options.readOnly ?? false });
    const followed = setGraph(info);
    void reloadSchema();
    await followed;
    opening.set(false);
    return true;
  } catch (raw) {
    const error = raw as NativeError;
    // The graph that was open still is, unless reopening the same one failed both ways: show what is true.
    const now = (error.detail.current as GraphInfo | null | undefined) ?? null;
    if (now?.path !== graph()?.path || now?.readOnly !== graph()?.readOnly) await setGraph(now);
    opening.set(false);
    if (options.quiet) throw error;
    if (error.kind === "old_format" && hooks.offerRebuild) {
      // Written by an older HawDB: offer to make it again rather than show the engine's integrity error.
      hooks.offerRebuild(String(error.detail.path ?? path));
    } else {
      toastError(openErrorMessage(error), tr(error.kind === "locked" ? "notify.open.locked_title" : "notify.open.failed_title"));
    }
    return false;
  }
}

export async function closeGraph() {
  await call("graph.close");
  await setGraph(null);
}

/** Reads the open graph's schema again. */
export async function reloadSchema() {
  try {
    const next = await call<GraphSchema>("graph.schema");
    // The schema's labels take their colours in name order, so a label keeps its colour whatever a
    // query happens to return first.
    registerLabels(next.labels.map((label) => label.name));
    batch(() => {
      schema.set(next);
      schemaError.set(null);
    });
  } catch (error) {
    schemaError.set((error as NativeError).message);
  }
  // What the labels mean follows what labels there are. The sidebar reads without it.
  ontology.set(await call<Ontology>("graph.ontology").catch(() => null));
}

/** Sources and history belong to the open graph; reads both again, and the recent graphs. */
export async function reloadLists() {
  try {
    const lists = await call<{ sources: Source[]; history: HistoryEntry[]; recent: string[] }>("graph.lists");
    batch(() => {
      sources.set(lists.sources);
      history.set(lists.history);
      recent.set(lists.recent);
    });
  } catch (error) {
    console.warn("the graph's lists were not read:", error);
  }
}

export async function forgetRecent(path: string) {
  try {
    recent.set(await call<string[]>("graph.forgetRecent", { path }));
  } catch (error) {
    console.warn("the recent list was not changed:", error);
  }
}

/** A sync wrote to the open graph: what shows it should read it again. */
export function noteGraphWritten() {
  graphWritten.update((n) => n + 1);
}

// ---------------------------------------------------------------------------------------------------------
// The dialogs any part of the window may ask for (each is drawn by the area that owns it)

/** The Open graph / New graph dialog (`shell/GraphDialog.tsx`). */
/** `"import"` is a new graph with the CSV form straight after it. */
export const graphDialog = signal<"open" | "new" | "import" | null>(null);
/** Asks which graph to open, or what to call a new one and where to put it. */
export function pickGraph(create: boolean) {
  if (!opening()) graphDialog.set(create ? "new" : "open");
}

// ---------------------------------------------------------------------------------------------------------
// Startup

export interface StoredSettings {
  lastOpened: string | null;
  recent: string[];
  values: Record<string, string>;
  configDir: string;
}

/** Reads what the last run left: recent graphs, theme. Returns it for the caller to finish starting from. */
export async function loadSettings(): Promise<StoredSettings> {
  const stored = await call<StoredSettings>("settings.load");
  recent.set(stored.recent);
  configDir.set(stored.configDir);
  setThemeMode(stored.values.theme === "light" ? "light" : "dark", false);
  return stored;
}
