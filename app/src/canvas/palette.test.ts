import { expect, test } from "nsh/test";
import { forgetLabels, labelSlotOf, registerLabels, SLOTS, tone } from "./palette";

test("canvas palette: labels take slots in the order they are first seen, sorted when registered together", () => {
  forgetLabels();
  registerLabels(["Person", "Company"]);
  expect(labelSlotOf("Company")).toBe(0);
  expect(labelSlotOf("Person")).toBe(1);
  // One seen later takes the next slot, and keeps it.
  expect(labelSlotOf("Account")).toBe(2);
  registerLabels(["Account", "Zone"]);
  expect(labelSlotOf("Account")).toBe(2);
  expect(labelSlotOf("Zone")).toBe(3);
  // Another graph starts over.
  forgetLabels();
  expect(labelSlotOf("Zone")).toBe(0);
  forgetLabels();
  expect(SLOTS).toBe(8);
});

test("canvas palette: a status tone has a rule and an ink, and an unknown tone has neither", () => {
  expect(tone("good")?.rule).toBe("#0ca30c");
  expect(tone("warning")?.rule).toBe("#fab219");
  expect(tone("critical")?.rule).toBe("#d03b3b");
  expect(tone("muted")).toBe(null);
  expect(tone("nonsense")).toBe(null);
});
