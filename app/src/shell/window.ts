/**
 * The main window's life, which is shorter than the app's: on macOS closing it leaves the app in the Dock,
 * and the Dock, a file or a `khonsu` command brings it back. What it shows lives in `src/store/`, so it
 * comes back as it was.
 */
import { signal } from "nsh";
import { Window } from "nsh/desktop";

/** Whether the main window is open. */
export const windowOpen = signal(true);

/** Brings the main window forward, opening it again if it was closed. */
export function showWindow() {
  if (windowOpen()) Window.get("main")?.focus();
  else windowOpen.set(true);
}

let finish!: () => void;
const finished = new Promise<void>((resolve) => (finish = resolve));
let started = false;

/** What the app starts with (its settings, the graph it had open) is in place, or failed to be. */
export function startupDone() {
  started = true;
  finish();
}

/**
 * Runs what came from outside the window (a file opened from the Finder, a `khonsu` command) once the app
 * has started. Before that no graph is open yet, and the one it is about to open would take the place of
 * the one asked for. After it, `action` runs at once.
 */
export function afterStartup(action: () => void) {
  if (started) action();
  else void finished.then(action);
}
