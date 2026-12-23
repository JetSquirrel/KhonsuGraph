/** The shapes `sources.*` and `market.*` answer with, and the words for what they say. */
import { addStrings, tr, trf } from "../i18n";
import type { NativeError } from "../native";
import type { Json } from "../types";

addStrings({
  "sources.install_folder": ["从文件夹安装…", "From a Folder…"],
  "sources.install_zip": ["从 .zip 文件安装…", "From a .zip File…"],
  "sources.plugins_empty": ["没有可用的插件。可以从插件市场安装。", "No plugins are available. Install one from the marketplace."],
});

/** What a plugin declares it needs (`khonsu_plugin_protocol::Permissions`). */
export interface Permissions {
  network?: string[];
  read_files?: boolean;
  commands?: string[];
  notes?: string[];
}

/** A plugin a source can run on, as `sources.plugin` answers. */
export interface Plugin {
  id: string;
  name: string;
  version: string;
  description: string;
  permissions: Permissions;
  /** The folder it is installed in. */
  dir: string;
  builtin: boolean;
  /** Whether it may run: only an approved plugin does, and a change to it asks again. */
  approval: "approved" | "not_approved" | "changed";
}

/** A plugin in the list to choose from: with what it says of itself, when it may run and could say. */
export interface PluginChoice extends Plugin {
  describe?: Describe;
  /** Why an approved plugin could not describe itself. */
  error?: string;
}

export interface ConfigField {
  key: string;
  label: string;
  kind?: "string" | "number" | "bool" | "file" | "json";
  required?: boolean;
  /** Kept in the system keychain, never in the source's configuration. */
  secret?: boolean;
  help?: string;
  default?: Json;
}

/** What a plugin says of itself (`describe`). */
export interface Describe {
  name: string;
  version: string;
  description?: string;
  config?: ConfigField[];
  permissions?: Permissions;
  supports_incremental?: boolean;
}

export interface MergeStats {
  nodes_written: number;
  edges_written: number;
  skipped_edges: number;
  stale_nodes_removed: number;
  stale_edges_removed: number;
  warnings: string[];
}

/** How a sync went (`khonsu_core::plugin::SyncReport`); the fields the window says. */
export interface SyncReport {
  source: string;
  merge: MergeStats;
}

/** What a running sync or preview said last (`khonsu_core::plugin::SyncEvent`). */
export type SyncEvent =
  | { kind: "progress"; message: string; current?: number | null; total?: number | null }
  | { kind: "log"; level: string; message: string }
  | { kind: "counts"; nodes: number; edges: number };

export interface Preview {
  nodes: number;
  edges: number;
  labels: Record<string, number>;
  relationship_types: Record<string, number>;
  /** The first few records, each as its JSON. */
  samples: string[];
}

/** A source's last sync, as the list says it. */
export interface LastSync {
  at: number;
  ok: boolean;
  nodes: number;
  edges: number;
  message: string;
}

/** What a plugin declares, one line each; a line saying so when it declares nothing. */
export function permissionLines(permissions: Permissions | undefined): string[] {
  const lines: string[] = [];
  const network = permissions?.network ?? [];
  const commands = permissions?.commands ?? [];
  if (network.length > 0) lines.push(trf("permissions.network", network.join(", ")));
  if (permissions?.read_files) lines.push(tr("permissions.read_files"));
  if (commands.length > 0) lines.push(trf("permissions.commands", commands.join(", ")));
  lines.push(...(permissions?.notes ?? []));
  if (lines.length === 0) lines.push(tr("permissions.none"));
  return lines;
}

/** A sync's progress as one line. */
export function describeEvent(event: SyncEvent): string {
  switch (event.kind) {
    case "progress":
      return event.current != null && event.total != null ? `${event.message} (${event.current}/${event.total})` : event.message;
    case "log":
      return event.message;
    case "counts":
      return trf("sources.progress_counts", event.nodes, event.edges);
  }
}

/** Why a source could not be tested, saved or synced, in the window's words. */
export function failureText(error: NativeError): string {
  const label = String(error.detail.label ?? "");
  switch (error.kind) {
    case "read_only":
      return tr("sources.read_only");
    case "cancelled":
      return tr("sources.cancelled");
    case "field_required":
      return trf("sources.required", label);
    case "field_number":
      return trf("sources.not_a_number", label);
    case "keychain":
      return trf("sources.keychain_failed", error.message);
    default:
      return error.message;
  }
}

/** How long ago `secs` (Unix seconds) was; past a day, the date and time. */
export function timeAgo(secs: number): string {
  const d = Math.max(0, Math.floor(Date.now() / 1000) - secs);
  if (d < 60) return trf("time.seconds", d);
  if (d < 3600) return trf("time.minutes", Math.floor(d / 60));
  if (d < 86_400) return trf("time.hours", Math.floor(d / 3600));
  return formatUnixTime(secs);
}

/** `YYYY-MM-DD HH:MM:SS UTC`, as `khonsu_core::util::format_unix_time` writes it. */
export function formatUnixTime(secs: number): string {
  return `${new Date(secs * 1000).toISOString().slice(0, 19).replace("T", " ")} UTC`;
}
