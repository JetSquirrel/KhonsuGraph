import { expect, test } from "nsh/test";
import type { GraphEdge, GraphNode } from "../types";
import { caption, danglingEndpoints, edgeId, groupKeys, groupValue, hexColor, number, toEdge, toNode, truncate, valueText, type Colors, type Look } from "./nodes";

function person(id: number, name: string, community: number, city: string): GraphNode {
  return { id, labels: ["Person"], properties: { name, community, city, khonsu_source: "people" } };
}

const COLORS: Colors = {
  slot: (slot) => `slot-${slot}`,
  label: (label) => `label-${label}`,
  named: (name) => (name === "good" ? "green" : hexColor(name)),
  muted: () => "muted",
};

const look = (over: Partial<Look> = {}): Look => ({ caption: null, group: null, style: {}, colorSlots: [], sizeRange: null, ...over });

test("canvas nodes: shared plain values are offered for grouping and names are not", () => {
  const nodes = [person(1, "Ada", 1, "London"), person(2, "Bob", 1, "London"), person(3, "Cy", 2, "Paris"), person(4, "Di", 2, "Paris")];
  expect(groupKeys(nodes)).toEqual(["city", "community"]);
});

test("canvas nodes: an edge round trips its id", () => {
  const edge: GraphEdge = { id: 42, source: 1, target: 2, rel_type: "KNOWS", properties: {} };
  const drawn = toEdge(edge);
  expect(drawn.from).toBe("1");
  expect(drawn.to).toBe("2");
  expect(drawn.caption).toBe("KNOWS");
  expect(edgeId(drawn)).toBe(42);
  expect(edgeId({ id: "1->2#0" })).toBe(null);
  expect(edgeId({})).toBe(null);
});

test("canvas nodes: a caption is the preferred property, then a name-like one, then the label and id", () => {
  const node: GraphNode = { id: 7, labels: ["Host"], properties: { title: "db-1", zone: "eu", port: 5432, up: true } };
  expect(caption(node, null)).toBe("db-1");
  expect(caption(node, "zone")).toBe("eu");
  expect(caption(node, "port")).toBe("5432");
  expect(caption(node, "up")).toBe("true");
  expect(caption(node, "missing")).toBe("db-1");
  expect(caption({ id: 7, labels: ["Host"], properties: { tags: ["a"] } }, "tags")).toBe("Host #7");
  expect(caption({ id: 7, labels: [], properties: {} }, null)).toBe("node #7");
  // What every object has of its own accord is not a property.
  expect(caption({ id: 7, labels: ["Host"], properties: {} }, "constructor")).toBe("Host #7");
  expect(caption({ id: 1, labels: [], properties: { name: "x".repeat(40) } }, null)).toBe(`${"x".repeat(25)}…`);
  expect(truncate("短短", 2)).toBe("短短");
  expect(truncate("一二三", 2)).toBe("一…");
});

test("canvas nodes: a group value is a plain value, and numbers are read from text too", () => {
  const node: GraphNode = { id: 1, labels: [], properties: { a: "x", b: "", c: 3, d: false, e: null, f: [1], g: " 2.5 ", h: "two" } };
  expect(["a", "b", "c", "d", "e", "f", "zz"].map((key) => groupValue(node, key))).toEqual(["x", null, "3", "false", null, null, null]);
  expect(["c", "g", "h", "b", "d"].map((key) => number(node, key))).toEqual([3, 2.5, null, null, null]);
});

test("canvas nodes: a node takes its label's color unless it is grouped or a color property says its state", () => {
  const ada = person(1, "Ada", 1, "London");
  expect(toNode(ada, look(), COLORS)).toMatchObject({ id: "1", caption: "Ada", category: "Person", color: "label-Person" });
  expect(toNode(ada, look(), COLORS).group).toBe(undefined);

  // Grouped: the group gives the color, so the node has none of its own.
  const grouped = toNode(ada, look({ group: "city" }), COLORS);
  expect(grouped.group).toBe("London");
  expect(grouped.color).toBe(undefined);
  // No value for the grouping property: back to the label's color.
  expect(toNode(ada, look({ group: "team" }), COLORS).color).toBe("label-Person");

  // A color property wins over both; the group still gathers the node.
  const slots = ["Paris", "London"];
  const styled = toNode(ada, look({ group: "community", style: { color: "city" }, colorSlots: slots }), COLORS);
  expect(styled.group).toBe("1");
  expect(styled.color).toBe("slot-1");
  // A fixed color for a value, by name or as written; an unknown name falls back on the slot.
  expect(toNode(ada, look({ style: { color: "city", colors: [["London", "good"]] }, colorSlots: slots }), COLORS).color).toBe("green");
  expect(toNode(ada, look({ style: { color: "city", colors: [["London", "#d03b3b"]] }, colorSlots: slots }), COLORS).color).toBe("#d03b3b");
  expect(toNode(ada, look({ style: { color: "city", colors: [["London", "nonsense"]] }, colorSlots: slots }), COLORS).color).toBe("slot-1");
  // Without a value for the color property a node is muted.
  expect(toNode(ada, look({ style: { color: "state" } }), COLORS).color).toBe("muted");
});

test("canvas nodes: a sized node's area follows its value between the smallest and the largest", () => {
  const sized = (value: number, range: [number, number] | null) =>
    toNode({ id: 1, labels: [], properties: { load: value } }, look({ style: { size: "load" }, sizeRange: range }), COLORS).size;
  expect(sized(0, [0, 100])).toBe(6);
  expect(sized(100, [0, 100])).toBe(26);
  expect(sized(25, [0, 100])).toBe(16);
  expect(sized(500, [0, 100])).toBe(26);
  // One value on the canvas, or none noted yet: the usual size.
  expect(sized(5, [5, 5])).toBe(undefined);
  expect(sized(5, null)).toBe(undefined);
});

test("canvas nodes: relationship ends a result left out are found, each once", () => {
  const nodes = [person(1, "Ada", 1, "London")];
  const edges: GraphEdge[] = [
    { id: 1, source: 1, target: 9, rel_type: "KNOWS", properties: {} },
    { id: 2, source: 4, target: 9, rel_type: "KNOWS", properties: {} },
  ];
  expect(danglingEndpoints(nodes, edges)).toEqual([4, 9]);
  expect(danglingEndpoints(nodes, [])).toEqual([]);
});

test("canvas nodes: a value is shown as text, records in their own shapes", () => {
  expect(valueText(null)).toBe("NULL");
  expect(valueText("plain")).toBe("plain");
  expect(valueText(3)).toBe("3");
  expect(valueText(true)).toBe("true");
  expect(valueText([1, "a"])).toBe('[1,"a"]');
  expect(valueText({ _id: 4, labels: ["Person", "Admin"], name: "Ada" })).toBe("(:Person:Admin Ada #4)");
  expect(valueText({ _id: 4, labels: ["Person"] })).toBe("(:Person #4)");
  expect(valueText({ _id: 9, type: "KNOWS", source_id: 1, target_id: 2 })).toBe("[:KNOWS #9] 1→2");
  expect(valueText([{ _id: 1, labels: ["A"] }, { _id: 2, labels: ["B"] }])).toBe("(:A #1), (:B #2)");
  expect(valueText({ a: 1 })).toBe('{"a":1}');
});
