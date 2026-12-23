import { expect, open, test } from "nsh/test";

// Run with ./test.sh: it gives the window settings and a graph of its own, and the built-in CSV plugin with
// the repository's sample tables beside it as `csv/assets.csv` and `csv/links.csv`.
const DESKTOP = { width: 1440, height: 900, platform: "macos" as const };

async function start() {
  const app = await open("./App.tsx", DESKTOP);
  await app.waitFor("id:schema");
  await app.press("id:sidebar-tab-sources");
  return app;
}

type App = Awaited<ReturnType<typeof start>>;

/** Opens the CSV plugin's form from the list of plugins. */
async function openCsvForm(app: App) {
  await app.press("id:add-source");
  await app.waitFor("id:plugin-card-csv");
  expect(app.shows("text:Choose a source type")).toBe(true);
  expect(app.shows("text:Built-in")).toBe(true);
  await app.press("id:plugin-card-csv");
  await app.waitFor("id:source-name");
  expect(app.shows("text:Add CSV source")).toBe(true);
}

async function fillSample(app: App) {
  await app.type("id:source-field-node_file", "csv/assets.csv");
  await app.type("id:source-field-node_label_column", "kind");
  await app.type("id:source-field-edge_file", "csv/links.csv");
  await app.type("id:source-field-edge_type_column", "type");
}

test("sources form is the plugin's own fields, with its defaults and declared permissions", async () => {
  const app = await start();
  await openCsvForm(app);
  expect(app.value("id:source-name")).toBe("CSV");
  expect(app.value("id:source-field-delimiter")).toBe(",");
  expect(app.accessibility("id:source-field-infer_types")?.checked).toBe("true");
  expect(app.shows("text:Declared permissions: Read files you choose")).toBe(true);
  // A file field can be typed in or browsed for.
  expect(app.shows("id:source-browse-node_file")).toBe(true);
  await app.press("id:source-close");
  await app.waitFor("id:source-name", { state: "gone" });
});

test("sources form reports what a field got wrong, and a preview counts without writing", async () => {
  const app = await start();
  await openCsvForm(app);
  await app.clear("id:source-field-null_values");
  await app.type("id:source-field-null_values", "[not json");
  await app.press("id:source-preview");
  await app.waitFor("id:source-message-error");
  expect(app.texts().some((text) => text.startsWith("Missing values: "))).toBe(true);

  await app.clear("id:source-field-null_values");
  await fillSample(app);
  await app.press("id:source-preview");
  await app.waitFor("id:source-preview-box", { timeout: 20000 });
  expect(app.shows("text:Would import 12 nodes, 14 relationships")).toBe(true);
  expect(app.texts().some((text) => text.startsWith("Host · "))).toBe(true);
  expect(app.shows("text:Samples")).toBe(true);
  // Nothing was saved or written.
  await app.press("id:source-close");
  await app.waitFor("id:source-name", { state: "gone" });
  expect(app.shows("text:No data sources yet")).toBe(true);
});

test("sources import saves the source, syncs it into the graph, and the sidebar lists, resyncs, edits and removes it", async () => {
  const app = await start();
  await openCsvForm(app);
  await app.clear("id:source-name");
  await app.type("id:source-name", "Assets");
  await fillSample(app);
  await app.press("id:source-import");
  await app.waitFor("id:source-Assets", { timeout: 30000 });
  await app.waitFor("id:source-name", { state: "gone", timeout: 30000 });
  await app.waitFor("text:Wrote 12 nodes, 14 relationships");
  await app.waitUntil(() => app.texts().some((text) => /^Synced \d+s ago, 12 nodes, 14 relationships$/.test(text)));

  // The schema follows what was written.
  await app.press("id:sidebar-tab-schema");
  await app.waitFor("id:label-Host");
  await app.press("id:sidebar-tab-sources");

  // Syncing again from the sidebar.
  await app.press("id:source-sync-Assets");
  await app.waitUntil(() => app.texts().filter((text) => text.startsWith("Wrote ")).length >= 2, { timeout: 30000 });
  expect(app.enabled("id:source-sync-Assets")).toBe(true);

  // Editing opens the form with what was saved.
  await app.press("id:source-edit-Assets");
  await app.waitFor("id:source-name");
  expect(app.shows("text:Edit Assets")).toBe(true);
  expect(app.value("id:source-field-node_file")).toBe("csv/assets.csv");
  await app.press("id:source-close");
  await app.waitFor("id:source-name", { state: "gone" });

  // Removing asks first, and leaves the data.
  await app.press("id:source-remove-Assets");
  await app.waitFor("text:Remove source Assets?");
  await app.press("id:remove-cancel");
  expect(app.shows("id:source-Assets")).toBe(true);
  await app.press("id:source-remove-Assets");
  await app.press("id:remove-confirm");
  await app.waitFor("id:source-Assets", { state: "gone" });
  expect(app.shows("text:No data sources yet")).toBe(true);
  await app.press("id:sidebar-tab-schema");
  expect(app.shows("id:label-Host")).toBe(true);
});

test("sources a failed sync says why in the form and keeps it open", async () => {
  const app = await start();
  await openCsvForm(app);
  await app.clear("id:source-name");
  await app.type("id:source-name", "Missing");
  await app.type("id:source-field-node_file", "csv/nothing-here.csv");
  await app.type("id:source-field-node_label", "Thing");
  await app.press("id:source-import");
  await app.waitFor("id:source-message-error", { timeout: 30000 });
  expect(app.shows("id:source-name")).toBe(true);
  await app.press("id:source-close");
  // The source was saved before its first sync, so the list says how that went.
  await app.waitFor("id:source-Missing");
  expect(app.texts().some((text) => text.startsWith("Sync failed "))).toBe(true);
});

test("marketplace opens from the list of plugins and reads the marketplaces it knows", async () => {
  const app = await start();
  await app.press("id:add-source");
  await app.waitFor("id:choose-marketplace");
  await app.press("id:choose-marketplace");
  await app.waitFor("text:Plugin Marketplace");
  await app.waitFor("id:marketplace-loading", { state: "gone", timeout: 30000 });
  // The official marketplace is known from the start, reachable or not.
  expect(app.shows("id:marketplace-remove-official")).toBe(true);
  expect(app.shows("text:Marketplaces")).toBe(true);

  // An address that is no marketplace is refused in words, and nothing is added.
  await app.type("id:marketplace-location", "/nowhere/at/all");
  await app.press("id:marketplace-add");
  await app.waitFor("id:marketplace-message-error", { timeout: 30000 });

  await app.press("id:marketplace-close");
  await app.waitFor("text:Plugin Marketplace", { state: "gone" });
});

test("sources import pressed twice saves one source", async () => {
  const app = await start();
  await openCsvForm(app);
  await app.clear("id:source-name");
  await app.type("id:source-name", "Twice");
  await fillSample(app);
  await Promise.all([app.press("id:source-import"), app.press("id:source-import").catch(() => {})]);
  await app.waitFor("id:source-name", { state: "gone", timeout: 30000 });
  await app.waitFor("id:source-Twice");
  expect(app.count("id:source-Twice")).toBe(1);
});
