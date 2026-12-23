import { expect, open, test } from "nsh/test";

// Run with ./test.sh: it gives the window settings and a graph of its own (three Person, two Company,
// WORKS_AT and KNOWS), and the CSV plugin with sample tables beside it.
const DESKTOP = { width: 1440, height: 900, platform: "macos" as const };

async function start() {
  const app = await open("./App.tsx", DESKTOP);
  await app.waitFor("id:schema");
  return app;
}

test("sidebar schema lists labels, relationship types and their counts", async () => {
  const app = await start();
  for (const text of ["Labels", "Relationship types", "Person", "Company", "→ WORKS_AT", "→ KNOWS"]) {
    expect(app.texts()).toContain(text);
  }
  // Three people, two companies.
  const texts = app.texts();
  expect(texts[texts.indexOf("Person") + 1]).toBe("3");
  expect(texts[texts.indexOf("Company") + 1]).toBe("2");
  // No tables in this graph, so no heading for them.
  expect(app.shows("text:Tables")).toBe(false);
});

test("sidebar schema rows expand to properties and patterns, and collapse again", async () => {
  const app = await start();
  expect(app.shows("text:name")).toBe(false);
  await app.press("id:label-Person");
  await app.waitFor("text:name");
  await app.press("id:rel-WORKS_AT");
  await app.waitFor("text:(Person)→(Company)");
  await app.press("id:label-Person");
  await app.waitFor("text:name", { state: "gone" });
  expect(app.shows("text:(Person)→(Company)")).toBe(true);
});

test("sidebar sample query button shows on hover and runs a sample, which lands in the history", async () => {
  const app = await start();
  expect(app.viewStyle("id:label-Person-run")?.effectiveOpacity).toBe(0);
  await app.hover("id:label-Person");
  expect(app.viewStyle("id:label-Person-run")?.effectiveOpacity).toBe(1);
  await app.press("id:label-Person-run");
  // Pressing the button asks for a sample; it does not expand the row.
  expect(app.shows("text:(Person)→(Company)")).toBe(false);
  await app.press("id:sidebar-tab-history");
  await app.waitFor("id:history-0");
  expect(app.texts()).toContain("MATCH (n:Person)");
  expect(app.texts().some((text) => text.startsWith("Cypher · "))).toBe(true);

  // Clearing forgets it.
  await app.press("id:clear-history");
  await app.waitFor("text:No queries yet");
  expect(app.shows("id:history-0")).toBe(false);
});

test("sidebar refresh reads the schema again", async () => {
  const app = await start();
  await app.press("id:refresh-schema");
  await app.waitFor("id:label-Person");
  // The refresh belongs to the schema tab; the sources tab has Add in its place.
  await app.press("id:sidebar-tab-sources");
  expect(app.shows("id:refresh-schema")).toBe(false);
  expect(app.shows("id:add-source")).toBe(true);
  expect(app.shows("text:No data sources yet")).toBe(true);
});
