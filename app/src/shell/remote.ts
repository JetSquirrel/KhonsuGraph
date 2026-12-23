/**
 * `khonsu` commands reaching the window. Rust answers what only needs the graph (queries, checks, syncs);
 * what touches the views comes here as a `shell.remote` event and is answered with `shell.answer`: `khonsu
 * open`, `khonsu open --state`, `khonsu page presence`.
 */
import { isSpec } from "../page";
import { trf } from "../i18n";
import { call, onNative } from "../native";
import { graph, noteGraphWritten, openGraph, reloadLists, reloadSchema, toast } from "../store/app";
import { addTab, openPage, runActiveReadOnly, snapshot } from "../store/workspace";
import type { Json, Language } from "../types";
import { reopenInvestigation } from "./investigation";
import { afterStartup, showWindow } from "./window";

/** `khonsu_page::remote::Message`, the kinds the views answer. */
export type RemoteMessage =
  | { kind: "presence" }
  | { kind: "state"; path?: string | null; active?: boolean }
  | { kind: "open"; paths?: string[]; text?: string | null; language?: Language | null; title?: string | null; run?: boolean };

const isInvestigation = (path: string) => /\.investigation$/i.test(path);

/** A message from a `khonsu` command that the views answer. */
export async function answer(message: RemoteMessage): Promise<Json> {
  switch (message.kind) {
    case "presence":
      return {};
    case "state": {
      const open = graph();
      const only = message.path ?? undefined;
      const shown = snapshot(only, message.active ?? false);
      shown.graph = open?.path ?? null;
      shown.read_only = open?.readOnly ?? false;
      if (only !== undefined && shown.tabs.length === 0) return { error: { kind: "not_open", message: "no tab shows that file" } };
      return shown;
    }
    case "open": {
      showWindow();
      const opened: Json[] = [];
      for (const path of message.paths ?? []) {
        if (await call<boolean>("graph.isGraphDir", { path })) {
          afterStartup(() => void openGraph(path));
          opened.push({ graph: path });
        } else if (isSpec(path)) {
          afterStartup(() => openPage(path));
          opened.push({ page: path });
        } else if (isInvestigation(path)) {
          afterStartup(() => void reopenInvestigation(path));
          opened.push({ investigation: path });
        } else {
          return { error: { kind: "not_openable", message: `${path} is not a graph, a .page file or an investigation` } };
        }
      }
      if (typeof message.text === "string") {
        const run = message.run ?? false;
        const { language, text } = message;
        afterStartup(() => {
          addTab(language ?? "cypher", text);
          // A command asked, not the person: it only reads.
          if (run) runActiveReadOnly();
        });
        opened.push({ query: true, run });
      }
      return { delivered: true, opened };
    }
    default:
      return { error: { kind: "internal", message: "answered by the listener" } };
  }
}

/** Listens for commands for the window's life. */
export function startRemote() {
  onNative("shell.remote", (event: { id: number; message: RemoteMessage }) => {
    answer(event.message)
      .catch((error): Json => ({ error: { kind: "internal", message: String(error instanceof Error ? error.message : error) } }))
      .then((reply) => call("shell.answer", { id: event.id, reply }))
      .catch((error) => console.warn("a khonsu command was not answered:", error));
  });
  // `khonsu query --write` changed the graph: what the window shows of it is stale.
  onNative("sources.wrote", (event: { keyword: string }) => {
    void reloadLists();
    void reloadSchema();
    noteGraphWritten();
    toast(trf("notify.remote.wrote", event.keyword));
  });
}
