import { expect, open, test } from "nsh/test";

// Run with ./test.sh: it gives the window settings and a graph of its own.
const DESKTOP = { width: 1440, height: 900, platform: "macos" as const };

test("the window opens with the graph it had last", async () => {
  const app = await open("./App.tsx", DESKTOP);
  await app.waitFor("text:KhonsuGraph");
  // Nothing to come back to yet, so the home page is in front of the tabs.
  await app.waitFor("id:home");
  expect(app.shows("id:home")).toBe(true);
});
