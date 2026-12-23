/**
 * Updates from KhonsuGraph's GitHub releases. Rust does the work (`shell/update.rs`: the check, the
 * download, its size, SHA-256 and signing team, the swap as the app quits) and says where it stands in
 * `shell.update` events; here is what the window keeps of it and asks of it.
 */
import { signal } from "nsh";
import { Application } from "nsh/desktop";
import { call, callSync, onNative } from "../native";
import { boot } from "./boot";

export type UpdateStatus =
  /** Not checked since launch. */
  | { state: "idle" }
  | { state: "checking" }
  | { state: "upToDate" }
  /** A newer release this copy cannot install itself: the status bar links to its page. */
  | { state: "available"; tag: string; url: string }
  | { state: "downloading"; tag: string }
  /** Unpacked and waiting for KhonsuGraph to quit. */
  | { state: "ready"; tag: string }
  | { state: "failed"; error: string };

export const updateStatus = signal<UpdateStatus>({ state: "idle" });
/** Whether the check runs at launch: only once someone has turned it on. */
export const updateAtLaunch = signal(boot.updateAtLaunch);

/** Asks GitHub for the latest release and downloads a newer one. Nothing while one is on its way or waits. */
export function checkForUpdates() {
  call("shell.updateCheck").catch((error) => console.warn("the update check did not start:", error));
}

/** Turns the launch check on or off and remembers the choice. Turning it on checks now, not at the next launch. */
export function toggleUpdateAtLaunch() {
  const on = !updateAtLaunch();
  updateAtLaunch.set(on);
  call("settings.set", { key: "update_check", value: on ? "on" : "off" }).catch((error) => console.warn("update_check not saved:", error));
  if (on) checkForUpdates();
}

/** Quits, puts the downloaded release in place, and opens it. */
export function restartToUpdate() {
  // Quitting installs it; only asked this way does it reopen.
  if (callSync<boolean>("shell.updateRelaunch")) Application.quit();
}

/** Follows the status for the window's life, and checks now if the setting says to. */
export function startUpdates() {
  onNative("shell.update", (status: UpdateStatus) => updateStatus.set(status));
  if (updateAtLaunch()) checkForUpdates();
}
