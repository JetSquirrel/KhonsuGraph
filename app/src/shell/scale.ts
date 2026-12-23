/**
 * Interface size: one setting, in a few named steps rather than a free slider, because a 15.3px base only
 * buys blurry text.
 *
 * The step scales every text in the window (`setFontScale`). Lengths written in the layout stay as they
 * are, so the few containers that would squeeze larger text or leave smaller text adrift (a dialog's
 * width, the status bar's height) take theirs from `design`. The choice is remembered like the language.
 */
import { setFontScale, signal } from "nsh";
import { call } from "../native";
import { boot } from "./boot";

export type UiSize = "small" | "default" | "large" | "xlarge";

export const UI_SIZES: readonly UiSize[] = ["small", "default", "large", "xlarge"];

/** The text size each step stands for: 14px is the app's long-standing density. */
const FONT_SIZE: Record<UiSize, number> = { small: 13, default: 14, large: 16, xlarge: 18 };

/** An unknown stored value is the default size rather than an error: the setting is a preference, not data. */
export function uiSizeFromCode(code: string | null | undefined): UiSize {
  return UI_SIZES.find((size) => size === code) ?? "default";
}

/** One step larger, or the same when already the largest. */
export function largerSize(size: UiSize): UiSize {
  return UI_SIZES[Math.min(UI_SIZES.indexOf(size) + 1, UI_SIZES.length - 1)];
}

/** One step smaller, or the same when already the smallest. */
export function smallerSize(size: UiSize): UiSize {
  return UI_SIZES[Math.max(UI_SIZES.indexOf(size) - 1, 0)];
}

/** How much larger than the default size text is drawn at `size`. */
export const scaleOf = (size: UiSize) => FONT_SIZE[size] / FONT_SIZE.default;

export const uiSize = signal<UiSize>(uiSizeFromCode(boot.uiSize));

setFontScale(scaleOf(uiSize()));

/** A length designed in pixels at the default size, scaled to the current one. Reactive where it is read. */
export const design = (pixels: number) => pixels * scaleOf(uiSize());

/** Switches to `size` and remembers it. */
export function setUiSize(size: UiSize) {
  if (size === uiSize()) return;
  uiSize.set(size);
  setFontScale(scaleOf(size));
  call("settings.set", { key: "ui_size", value: size }).catch((error) => console.warn("the interface size was not remembered:", error));
}

export const zoomIn = () => setUiSize(largerSize(uiSize()));
export const zoomOut = () => setUiSize(smallerSize(uiSize()));
export const zoomReset = () => setUiSize("default");
