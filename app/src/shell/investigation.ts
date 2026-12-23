/** Opening a saved investigation: its file, its graph, then a tab showing it run again. */
import { tr, trf } from "../i18n";
import { call, NativeError, pickPath } from "../native";
import { openGraph, opening, toastError } from "../store/app";
import { showInvestigation } from "../store/workspace";
import type { Json } from "../types";

interface Loaded {
  saved: Json;
  /** The investigation's graph. */
  graph: string;
  /** That graph is the one open. */
  isOpen: boolean;
  /** Its folder is there. */
  exists: boolean;
}

const failed = (error: unknown) => toastError(trf("investigation.open_failed", (error as NativeError).message));

/** Asks for a saved investigation and reopens it. */
export async function pickInvestigation() {
  let path: string | null;
  try {
    path = await pickPath("file", tr("investigation.open").replace(/…$/, ""));
  } catch (error) {
    toastError((error as NativeError).message);
    return;
  }
  if (path) await reopenInvestigation(path);
}

/**
 * Reads a saved investigation, opens its graph unless that is already open, and shows it in a new tab. A
 * file or graph it cannot use is reported.
 */
export async function reopenInvestigation(path: string) {
  // At startup the last graph is still opening, and only one can open at a time. Wait for it, or the
  // request would be lost without a word.
  while (opening()) await new Promise((resolve) => setTimeout(resolve, 100));
  let loaded: Loaded;
  try {
    loaded = await call<Loaded>("shell.loadInvestigation", { path });
  } catch (error) {
    failed(error);
    return;
  }
  if (loaded.isOpen) await showReopened(loaded.saved);
  else if (!loaded.exists) toastError(trf("investigation.graph_missing", loaded.graph));
  else if (await openGraph(loaded.graph)) await showReopened(loaded.saved);
}

async function showReopened(saved: Json) {
  try {
    showInvestigation(saved, await call<Json>("shell.reopenInvestigation", { saved }));
  } catch (error) {
    failed(error);
  }
}
