/**
 * The window's words, in Chinese and English: `tr("sidebar.tab.schema")`, and `trf("…", a, b)` for a
 * sentence with `{}` placeholders, filled in order. `tr` reads the language signal, so text that calls
 * it in JSX follows a language switch.
 */
import { signal } from "nsh";
import { call } from "../native";
import { STRINGS } from "./strings";

export type UiLanguage = "zh" | "en";

const current = signal<UiLanguage>("en");

export const language = () => current();

/** The language to start in: the stored choice, else the system's. */
export function initLanguage(stored: string | undefined, systemLocale: string) {
  current.set(stored === "en" || stored === "zh" ? stored : systemLocale.toLowerCase().startsWith("zh") ? "zh" : "en");
}

/** Switches the language and remembers the choice. */
export function setLanguage(next: UiLanguage) {
  current.set(next);
  call("settings.set", { key: "language", value: next }).catch((error) => console.warn("the language was not remembered:", error));
}

const extra: Record<string, readonly [string, string]> = {};

/**
 * Adds an area's own strings, `key → [zh, en]`, beside the shared table (`strings.ts`): call it at the top
 * of the area's module with keys under the area's name.
 */
export function addStrings(table: Record<string, readonly [string, string]>) {
  Object.assign(extra, table);
}

/** `key` in the current language; the Chinese text, then the key itself, when it has none. */
export function tr(key: string): string {
  const entry = STRINGS[key] ?? extra[key];
  if (!entry) return key;
  return (current() === "zh" ? entry[0] : entry[1]) || entry[0] || key;
}

/** `tr(key)` with its `{}` placeholders filled in order. Placeholders past the arguments stay. */
export function trf(key: string, ...args: (string | number)[]): string {
  let next = 0;
  return tr(key).replace(/\{\}/g, (hole) => (next < args.length ? String(args[next++]) : hole));
}

/** `a` and `b` as one line. In English a part that is its own sentence follows a full stop, not a comma. */
export function join(a: string, b: string): string {
  const head = a.replace(/[.,，。]+$/, "");
  if (current() === "zh") return `${head}，${b}`;
  return /^\p{Lu}/u.test(b) ? `${head}. ${b}` : `${head}, ${b}`;
}

/** `1234 ms` as `1.23 s`. */
export function formatDuration(ms: number): string {
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`;
}
