/**
 * What Rust found as the window started (`shell.start`): asked once, as this module loads, so the first
 * frame is already drawn at the remembered interface size. The call also starts what runs for the window's
 * life on the Rust side: the log file and crash hook, and the line `khonsu` commands reach the window by.
 */
import { callSync } from "../native";

export interface Boot {
  /** KhonsuGraph's version. */
  version: string;
  /** The HawDB it is built on. */
  hawdb: string;
  /** The report of a crash the last run left, not yet told about. */
  crash: { path: string; summary: string } | null;
  /** The `update_check` setting is on. */
  updateAtLaunch: boolean;
  /** The stored interface size, if any. */
  uiSize: string | null;
}

function start(): Boot {
  try {
    return callSync<Boot>("shell.start");
  } catch (error) {
    console.warn("the shell did not start:", error);
    return { version: "", hawdb: "", crash: null, updateAtLaunch: false, uiSize: null };
  }
}

export const boot = start();
