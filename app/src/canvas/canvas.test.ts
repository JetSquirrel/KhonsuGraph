import { GraphEngine } from "nsh-graph/core";
import { expect, test } from "nsh/test";
import { GraphCanvasModel } from "./canvas";

/** A canvas handed nsh-graph's own engine as a `GraphView` does, with two joined nodes on it. */
function attached() {
  const canvas = new GraphCanvasModel();
  const engine = new GraphEngine({}, null);
  engine.setData({ nodes: [{ id: "1" }, { id: "2" }], edges: [{ id: "e", from: "1", to: "2" }] });
  canvas.controller._attach(engine, () => {}, () => null, () => {});
  engine.selectNodes(["1"]);
  return { canvas, engine };
}

test("canvas look: highlight none keeps a picked node from fading the rest", () => {
  const { canvas, engine } = attached();
  expect([...(engine.focus()?.nodes ?? [])].sort()).toEqual([0, 1]);
  canvas.setLook(null, "none");
  expect(engine.focus()).toBe(null);
  canvas.setLook(null, null);
  expect(engine.focus() === null).toBe(false);
});

test("canvas look: labels focus captions only around the hovered or picked node", () => {
  const { canvas, engine } = attached();
  expect(canvas.labelMode()).toBe("auto");
  canvas.setLook("focus", null);
  expect(canvas.labelMode()).toBe("never");
  canvas.hovering.set(true);
  expect(canvas.labelMode()).toBe("auto");
  canvas.hovering.set(false);
  canvas.controller._report({ selection: engine.selection() });
  expect(canvas.labelMode()).toBe("auto");
  canvas.setLook("all", null);
  expect(canvas.labelMode()).toBe("always");
  canvas.setLook("none", null);
  expect(canvas.labelMode()).toBe("never");
});
