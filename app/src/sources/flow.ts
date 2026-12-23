/**
 * What the sources' dialogs are showing and the steps between them: choosing a plugin, confirming the
 * permissions it declares, configuring it, syncing, removing, and rebuilding a graph from its sources.
 * `<SourcesHost />` (`index.tsx`) draws whatever `dialog` holds.
 */
import { signal } from "nsh";
import { platform } from "process";
import { tr, trf } from "../i18n";
import { call, callSync, NativeError, pickPath } from "../native";
import { noteGraphWritten, openGraph, reloadLists, reloadSchema, syncing, toast, toastError } from "../store/app";
import type { Source } from "../types";
import { describeEvent, failureText, type Describe, type Plugin, type PluginChoice, type SyncEvent, type SyncReport } from "./model";

/** The one dialog of this area that is open, if any. */
export type SourcesDialog =
  | { kind: "choose"; plugins: PluginChoice[] }
  | { kind: "permissions"; plugin: Plugin; existing: Source | null }
  | { kind: "form"; plugin: Plugin; describe: Describe; directoryFields: string[]; existing: Source | null }
  | { kind: "remove"; source: Source }
  | { kind: "rebuild"; path: string; sources: string[]; missing: string[] };

export const dialog = signal<SourcesDialog | null>(null);
export const closeDialog = () => dialog.set(null);

/** What the running sync or preview said last, as one line; `null` until it says something. */
export const progressLine = signal<string | null>(null);

const said = (error: unknown) => toastError((error as NativeError).message);

// ---------------------------------------------------------------------------------------------------------
// Adding and editing

/** Pick a plugin, then configure a new source with it. */
export function openAddSource(): void {
  call<PluginChoice[]>("sources.plugins").then((plugins) => dialog.set({ kind: "choose", plugins }), said);
}

/** The CSV form for the open graph, without choosing a plugin first. Falls back to the picker if the CSV plugin can't be found. */
export function openCsvSource(): void {
  call<Plugin>("sources.plugin", { id: "csv" }).then((plugin) => beginConfigure(plugin, null), openAddSource);
}

/** Edit a configured source. */
export function openEditSource(source: Source): void {
  call<Plugin>("sources.plugin", { id: source.plugin }).then((plugin) => beginConfigure(plugin, source), said);
}

/** Goes on to a new source with the installed plugin `id`; rejects when there is no such plugin. */
export async function configurePlugin(id: string): Promise<void> {
  beginConfigure(await call<Plugin>("sources.plugin", { id }), null);
}

/**
 * Confirm a third-party plugin's permissions once per version, then configure the source. Until it is
 * approved nothing of the plugin runs: the dialog shows what its manifest declares.
 */
export function beginConfigure(plugin: Plugin, existing: Source | null): void {
  if (plugin.approval === "approved") describeThenForm(plugin, existing);
  else dialog.set({ kind: "permissions", plugin, existing });
}

/** The person allowed the plugin the permissions dialog shows. */
export function approve(plugin: Plugin, existing: Source | null): void {
  closeDialog();
  call<Plugin>("sources.approve", { id: plugin.id }).then((approved) => describeThenForm(approved, existing), said);
}

/** Asks an approved plugin what it takes, which runs it, and opens the form. */
function describeThenForm(plugin: Plugin, existing: Source | null): void {
  call<{ describe: Describe; directoryFields: string[] }>("sources.describe", { id: plugin.id }).then(
    ({ describe, directoryFields }) => dialog.set({ kind: "form", plugin, describe, directoryFields, existing }),
    said,
  );
}

/** Whether the system's open dialog takes a file or a folder in one prompt. Elsewhere each is asked for by name. */
export const PICKS_EITHER = platform === "macos";

/**
 * Install a plugin from a folder holding `khonsu-plugin.json`, or a `.zip` of one. `kind` says which to ask
 * for where the system's dialog cannot offer both.
 */
export async function installPlugin(kind: "folder" | "file" | "any" = PICKS_EITHER ? "any" : "folder"): Promise<void> {
  try {
    const path = await pickPath(kind, tr("plugins.install").replace(/…$/, ""));
    if (!path) return;
    const plugin = await call<Plugin>("sources.install", { path });
    toast(trf("plugins.installed", plugin.name, plugin.version));
  } catch (error) {
    said(error);
  }
}

// ---------------------------------------------------------------------------------------------------------
// Syncing

/** The sync the status bar is following: the source's name, until `finishSync`. */
let following: string | null = null;

/** Rust said what the running sync or preview is doing. */
export function noteProgress(event: SyncEvent | undefined): void {
  if (!event || typeof event !== "object") return;
  const line = describeEvent(event);
  progressLine.set(line);
  if (following !== null && syncing() !== null) syncing.set(`${following} — ${line}`);
}

/** Stops the running sync or preview; the plugin process is killed. */
export function cancelSync(): void {
  try {
    callSync("sources.cancel");
  } catch (error) {
    console.warn("the sync was not stopped:", error);
  }
}

/**
 * Show a running sync of the source named `name` in the status bar, with the plugin's latest progress line,
 * until `finishSync` clears it.
 */
export function showSyncProgress(name: string): void {
  following = name;
  progressLine.set(null);
  syncing.set(name);
}

/** How a sync ended, in a toast: what it wrote, and what it left out with the reasons. */
export function sayReport(report: SyncReport): void {
  const m = report.merge;
  let text = trf("sources.done", m.nodes_written, m.edges_written);
  const stale = m.stale_nodes_removed + m.stale_edges_removed;
  if (stale > 0) text += trf("sources.done_stale", stale);
  if (m.skipped_edges > 0) {
    text += trf("sources.done_skipped", m.skipped_edges);
    toast(`${text}\n${(m.warnings ?? []).join("\n")}`, { kind: "warning" });
  } else {
    toast(text, { kind: "success" });
  }
}

/** The graph has what a sync wrote: show it as it now is, open pages included. */
export function graphChanged(): void {
  void reloadSchema();
  noteGraphWritten();
}

/** A sync ended: say how, and show the graph as it now is. `failure` is why it did not finish. */
export function finishSync(report: SyncReport | null, failure?: string): void {
  following = null;
  syncing.set(null);
  void reloadLists();
  if (report) {
    sayReport(report);
    graphChanged();
  } else {
    toastError(failure ?? "", tr("sources.failed"));
  }
}

async function syncWithMode(source: Source, mode: "incremental" | "full"): Promise<void> {
  showSyncProgress(source.name);
  try {
    finishSync(await call<SyncReport>("sources.sync", { id: source.id, mode }));
  } catch (error) {
    finishSync(null, failureText(error as NativeError));
  }
}

/** Sync a configured source from the sidebar (incremental when a cursor exists, otherwise full). */
export function syncSource(source: Source): void {
  void syncWithMode(source, source.cursor != null ? "incremental" : "full");
}

/** Force a full sync of a configured source even when an incremental cursor exists (pruning stale records). */
export function fullSyncSource(source: Source): void {
  void syncWithMode(source, "full");
}

/** Asks before removing a source. */
export function removeSource(source: Source): void {
  dialog.set({ kind: "remove", source });
}

/** Remove a source and its keychain entries. Nodes it wrote stay in the graph. */
export async function confirmRemove(source: Source): Promise<void> {
  closeDialog();
  try {
    await call("sources.remove", { id: source.id });
  } catch (error) {
    said(error);
  }
  void reloadLists();
}

// ---------------------------------------------------------------------------------------------------------
// Syncs a `khonsu` command started in this window

/** `sources.syncStarted`: the source's name, however the event carries it. */
export function remoteSyncStarted(payload: unknown): void {
  const p = payload as { name?: unknown; source?: unknown } | string | null;
  const source = typeof p === "object" && p !== null ? p.source : undefined;
  const name =
    typeof p === "string"
      ? p
      : typeof p?.name === "string"
        ? p.name
        : typeof source === "string"
          ? source
          : typeof (source as { name?: unknown } | undefined)?.name === "string"
            ? String((source as { name: string }).name)
            : "";
  showSyncProgress(name);
}

/** `sources.syncEnded`: the sync's report, or why it failed, however the event carries a `Result`. */
export function remoteSyncEnded(payload: unknown): void {
  const p = (payload ?? {}) as Record<string, unknown>;
  const isReport = (value: unknown): value is SyncReport => typeof value === "object" && value !== null && "merge" in value;
  const report = [p.report, p.Ok, p.ok, p.result, p].find(isReport) ?? null;
  if (report) {
    finishSync(report);
    return;
  }
  const failure = [p.error, p.Err, p.err, p.message, payload].find((value) => typeof value === "string" || (typeof value === "object" && value !== null && "message" in value));
  const text = typeof failure === "string" ? failure : String((failure as { message?: unknown } | undefined)?.message ?? "");
  finishSync(null, text);
}

// ---------------------------------------------------------------------------------------------------------
// Rebuilding

/**
 * A graph an older HawDB wrote cannot be opened: offer to make it again from its data sources (see
 * `khonsu_core::rebuild`), then open it.
 */
export function offerRebuild(path: string): void {
  call<{ sources: string[]; missing: string[] }>("sources.rebuildInfo", { path }).then(
    (info) => dialog.set({ kind: "rebuild", path, sources: info.sources, missing: info.missing }),
    said,
  );
}

interface Rebuilt {
  nodes: number;
  edges: number;
  backup: string;
  failed: { source: string; error: string }[];
}

export async function runRebuild(path: string): Promise<void> {
  closeDialog();
  toast(trf("rebuild.running", path));
  try {
    const report = await call<Rebuilt>("sources.rebuild", { path });
    let text = trf("rebuild.done", report.nodes, report.edges, report.backup);
    if (report.failed.length === 0) {
      toast(text, { kind: "success" });
    } else {
      for (const failed of report.failed) text += `\n${failed.source}: ${failed.error}`;
      toast(text, { kind: "warning" });
    }
    void openGraph(path);
  } catch (error) {
    toastError((error as NativeError).message, tr("rebuild.failed"));
  }
}
