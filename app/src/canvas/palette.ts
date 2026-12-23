/**
 * The series palette graphs draw from, and the colors of node labels.
 *
 * Eight distinct hues, in a fixed order that keeps every adjacent pair apart under the common
 * color-vision deficiencies, with steps chosen per mode: the dark ones are lifted to read on a dark
 * surface, not the light ones reused. They are the theme's `chart-1` … `chart-8` (`theme.json`).
 *
 * A series takes its slot by its position in the query's columns or rows, so a color names the series
 * wherever it shows: line, bar, legend and tooltip alike. Past eight the slots repeat.
 *
 * Every function here reads the color scheme, so JSX and computeds that call them follow a switch
 * between light and dark.
 */
import { colorScheme, signal, token } from "nsh";

/** How many distinct colors the palette holds. */
export const SLOTS = 8;

const SERIES_TOKENS = ["chart-1", "chart-2", "chart-3", "chart-4", "chart-5", "chart-6", "chart-7", "chart-8"] as const;

const isDark = () => colorScheme() === "dark";

/** The palette for the current mode, slot 0 first. */
export function series(): string[] {
  // The tokens change with the scheme; reading it here makes that a dependency of whoever calls.
  colorScheme();
  return SERIES_TOKENS.map((name) => token(name));
}

/** The color of series `slot`. */
export function color(slot: number): string {
  colorScheme();
  return token(SERIES_TOKENS[((slot % SLOTS) + SLOTS) % SLOTS]);
}

/** A card `tone`'s two colors. */
export interface Tone {
  /** The rule across the card's top. */
  rule: string;
  /** What its value is set in. */
  ink: string;
}

/**
 * A card `tone`'s two colors: the rule across the card's top, and the ink its value is set in. A status
 * color bright enough to mark a rule is too faint to read as text on a light surface (amber most of
 * all), so the ink takes a darker step of the same hue there. `null` for an unknown tone.
 *
 * The status hues are kept apart from the series slots, so a warning card never reads as "series 4";
 * the card's label says what the color means.
 */
export function tone(name: string): Tone | null {
  const dark = isDark();
  switch (name) {
    case "accent":
      return { rule: color(0), ink: color(0) };
    case "good":
      return { rule: "#0ca30c", ink: dark ? "#0ca30c" : "#006300" };
    case "warning":
      return { rule: "#fab219", ink: dark ? "#fab219" : "#b45309" };
    case "critical":
      return { rule: "#d03b3b", ink: dark ? "#e66767" : "#d03b3b" };
    default:
      return null;
  }
}

/**
 * A page's page: a warm grey the block cards stand out from. In the dark the page keeps the
 * window's background and the cards are lifted instead, since there is no darker step to sink the
 * page to.
 */
export function page(): string {
  return isDark() ? token("background") : "#f7f7f5";
}

/** A page block card's surface, on `page()`. */
export function panel(): string {
  return isDark() ? "#1c1c1b" : "#ffffff";
}

/**
 * Node labels take palette slots in the order they are first seen, so two labels on one canvas never
 * share a color until the palette runs out. The schema registers its labels in sorted order when it
 * loads, which keeps a label's color the same in the sidebar and on the canvas. Opening another graph
 * starts over, so a graph's colors do not depend on what was open before it.
 */
const labelSlots: string[] = [];
/** Bumped when slots are given out or freed by `registerLabels` and `forgetLabels`, for what shows label colors. */
const labelsChanged = signal(0);

function labelSlot(label: string): number {
  const slot = labelSlots.indexOf(label);
  if (slot >= 0) return slot;
  labelSlots.push(label);
  return labelSlots.length - 1;
}

/** Gives `labels` their slots, in sorted order. Call it from a handler or a callback, not while rendering. */
export function registerLabels(labels: Iterable<string>) {
  const before = labelSlots.length;
  for (const label of [...labels].sort()) labelSlot(label);
  if (labelSlots.length !== before) labelsChanged.update((n) => n + 1);
}

/** Frees every label's slot; the next graph's schema takes them afresh. */
export function forgetLabels() {
  if (labelSlots.length === 0) return;
  labelSlots.length = 0;
  labelsChanged.update((n) => n + 1);
}

/** The slot of `label`, which it is given now if it has none. */
export function labelSlotOf(label: string): number {
  labelsChanged();
  return labelSlot(label);
}

/** The color of nodes labeled `label`. */
export function labelColor(label: string): string {
  return color(labelSlotOf(label));
}
