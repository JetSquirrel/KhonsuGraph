import { expect, test } from "nsh/test";
import { afterStartup, startupDone } from "./window";

test("window: what is asked for before the app has started waits, in order, and runs at once after", async () => {
  const ran: string[] = [];
  afterStartup(() => ran.push("graph"));
  afterStartup(() => ran.push("page"));
  await Promise.resolve();
  expect(ran).toEqual([]);
  startupDone();
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(ran).toEqual(["graph", "page"]);
  afterStartup(() => ran.push("later"));
  expect(ran).toEqual(["graph", "page", "later"]);
});
