/** The home page: recent graphs, and an overview of the open one. */
import { Image, Scroll, Text, View } from "nsh";
import { Button as BaseButton } from "nsh/base";
import { Folder, FolderOpen, Plus, X } from "nsh-icon-lucide";
import logo from "../../assets/logo.png";
import { tr, trf } from "../i18n";
import { openAddSource } from "../sources";
import { forgetRecent, graph, graphDialog, openGraph, opening, pickGraph, recent, schema, schemaError, setHome } from "../store/app";
import { activeTab, focusActiveEditor, insertQuery, runActive, tabs } from "../store/workspace";
import type { GraphInfo } from "../types";
import { Button, Icon, IconButton, Spinner, Tooltip } from "../ui";
import { isWork } from "../workspace/logic";
import { browseQuery, graphSampleQuery, overviewLabels, sampleForLabel } from "./queries";
import { design } from "./scale";

/** Whether any tab holds something of the person's. */
function hasWork(): boolean {
  return tabs().some((tab) => (tab.kind === "query" ? isWork(tab.language, tab.text()) : true));
}

/** Back to the tabs just as they were. */
function continueWork() {
  setHome(false);
  focusActiveEditor();
}

/** Runs a query the app wrote, in the tab if it holds nothing of the person's, and shows the result in `view`. */
function explore(text: string, view: "table" | "graph") {
  const tab = activeTab();
  // A tab that holds only what a new one starts with is the app's to fill.
  if (tab?.kind === "query" && tab.language === "cypher" && !isWork("cypher", tab.text())) tab.text.set("");
  insertQuery("cypher", text, false);
  const shown = activeTab();
  if (shown?.kind === "query") shown.results.view.set(view);
  runActive();
}

function ReadOnlyBadge() {
  return (
    <View class="rounded-md border border-border px-1.5">
      <Text class="text-xs text-foreground">{tr("title_bar.read_only")}</Text>
    </View>
  );
}

/** What's in the open graph and what can be done with it. */
function Overview(props: { info: GraphInfo }) {
  const counts = () => schema();
  const hasNodes = () => (counts()?.node_count ?? 0) > 0;
  return (
    <View class="gap-3 rounded-lg border border-border p-4" style={{ width: design(520) }} testID="home-overview">
      <View class="gap-1">
        <View class="flex-row items-center gap-2">
          <Text class="text-lg font-semibold text-foreground">{props.info.name}</Text>
          <If when={props.info.readOnly}>
            <ReadOnlyBadge />
          </If>
        </View>
        <Text class="font-mono text-xs text-muted-foreground">{props.info.path}</Text>
      </View>
      <If
        when={counts()}
        else={
          <If
            when={schemaError()}
            else={
              <View class="flex-row items-center gap-2">
                <Spinner size={12} />
                <Text class="text-sm text-muted-foreground">{tr("sidebar.loading")}</Text>
              </View>
            }
          >
            {(error) => <Text class="text-sm text-destructive">{error()}</Text>}
          </If>
        }
      >
        {(found) => (
          <View class="gap-3">
            <Text class="text-sm text-foreground" testID="home-counts">
              {trf("home.counts", found().node_count, found().relationship_count)}
            </Text>
            <If when={found().labels.length > 0}>
              <View class="gap-1">
                <Text class="text-xs text-muted-foreground">{tr("home.labels")}</Text>
                <View class="flex-row flex-wrap items-center gap-1">
                  <Each of={overviewLabels(found()).shown} key={(label) => label.name}>
                    {(label) => (
                      <BaseButton
                        testID={`home-label-${label().name}`}
                        onPress={() => explore(sampleForLabel(label().name), "table")}
                        tooltip={<Tooltip text={tr("sidebar.sample_query")} />}
                        class="h-6 flex-row items-center rounded-md border border-border px-2 hover:bg-accent"
                      >
                        <Text class="text-xs text-foreground">{`${label().name} · ${label().count}`}</Text>
                      </BaseButton>
                    )}
                  </Each>
                  <If when={overviewLabels(found()).more > 0}>
                    <Text class="text-xs text-muted-foreground">{trf("home.more_labels", overviewLabels(found()).more)}</Text>
                  </If>
                </View>
              </View>
            </If>
            <If when={found().node_count > 0 && found().relationship_count === 0}>
              <Text class="text-sm text-muted-foreground">{tr("home.nodes_only")}</Text>
            </If>
            <If when={!hasNodes()}>
              <Text class="text-sm text-muted-foreground">{tr(props.info.readOnly ? "home.empty_read_only" : "home.empty")}</Text>
            </If>
            <View class="flex-row flex-wrap gap-2">
              <If when={hasWork()}>
                <Button size="sm" variant="primary" label={tr("home.continue")} onPress={continueWork} testID="home-continue" />
              </If>
              <If when={hasNodes()}>
                <Button size="sm" variant={hasWork() ? "outline" : "primary"} label={tr("home.browse_nodes")} onPress={() => explore(browseQuery(), "table")} testID="home-browse" />
                <Button size="sm" variant="outline" label={tr("home.view_graph")} onPress={() => explore(graphSampleQuery(found().relationship_count), "graph")} testID="home-graph" />
              </If>
              <If when={!hasNodes() && !props.info.readOnly}>
                <Button size="sm" variant="primary" label={tr("home.add_data")} onPress={openAddSource} testID="home-add-data" />
              </If>
              <Button size="sm" variant="outline" label={tr("home.write_query")} onPress={continueWork} testID="home-write" />
            </View>
            <If when={hasNodes()}>
              <Text class="text-xs text-muted-foreground">{tr("home.sample")}</Text>
            </If>
          </View>
        )}
      </If>
    </View>
  );
}

function Recent() {
  return (
    <View class="mt-2 rounded-lg border border-border" style={{ width: design(520) }} testID="home-recent">
      <View class="border-b border-border px-3 py-2">
        <Text class="text-xs font-semibold text-muted-foreground">{tr("welcome.recent")}</Text>
      </View>
      <If when={recent().length === 0}>
        <Text class="px-3 py-2 text-sm text-muted-foreground">{tr("welcome.no_recent")}</Text>
      </If>
      <Each of={recent()} key={(path) => path}>
        {(path, index) => (
          <View class="flex-row items-center gap-2 px-3 py-1 hover:bg-secondary">
            <Icon name={Folder} size={14} tone="muted-foreground" />
            <BaseButton class="min-w-0 flex-1" onPress={() => void openGraph(path())} testID={`recent-${index()}`} accessibilityLabel={path()}>
              <Text class="font-mono text-sm text-foreground line-clamp-1">{path()}</Text>
            </BaseButton>
            <Button size="sm" variant="ghost" label={tr("welcome.read_only")} disabled={opening()} onPress={() => void openGraph(path(), { readOnly: true })} testID={`recent-ro-${index()}`} />
            <IconButton size="sm" icon={X} label={tr("welcome.forget")} onPress={() => void forgetRecent(path())} testID={`recent-forget-${index()}`} />
          </View>
        )}
      </Each>
    </View>
  );
}

/** The page shown with no graph open, when a graph opens with nothing to come back to, or when asked for. */
export function Home() {
  return (
    <Scroll class="flex-1" testID="home">
      <View class="min-h-full items-center justify-center gap-4 py-6">
        <If when={graph() === null}>
          <Image src={logo} class="size-24 rounded-xl" />
          <Text class="text-2xl font-bold text-foreground">KhonsuGraph</Text>
        </If>
        <Text class="text-sm text-muted-foreground">{tr("home.purpose")}</Text>
        <If when={graph()}>{(info) => <Overview info={info()} />}</If>
        <View class="flex-row gap-2">
          <Button variant={graph() ? "outline" : "primary"} icon={FolderOpen} label={tr("title_bar.open_graph")} disabled={opening()} onPress={() => pickGraph(false)} testID="welcome-open" />
          <Button variant="outline" label={tr("home.import_csv")} disabled={opening()} onPress={() => graphDialog.set("import")} testID="welcome-import" />
          <Button variant="ghost" icon={Plus} label={tr("title_bar.new_graph")} disabled={opening()} onPress={() => pickGraph(true)} testID="welcome-new" />
        </View>
        <If when={opening()}>
          <View class="flex-row items-center gap-2">
            <Spinner />
            <Text class="text-sm text-foreground">{tr("status_bar.opening")}</Text>
          </View>
        </If>
        <Recent />
        <Text class="text-center text-xs text-muted-foreground" style={{ width: design(520) }}>
          {tr("welcome.privacy")}
        </Text>
      </View>
    </Scroll>
  );
}
