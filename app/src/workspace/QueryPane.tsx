/** A query tab: its editor above its results, with a split the person drags; and the toolbar of the query tab in front. */
import { cleanup, computed, keymap, Text, View } from "nsh";
import { Button as BaseButton, Editor, ResizablePanel, ResizablePanelGroup } from "nsh/base";
import { ListTree, Play, Shapes } from "nsh-icon-lucide";
import { tr } from "../i18n";
import { opening } from "../store/app";
import { activeTab, editorMounted, editText, explainActive, runActive, running, setSemantic, type QueryTab } from "../store/workspace";
import { Button, Icon, IconButton, Spinner, Tooltip } from "../ui";
import { highlight } from "./highlight";
import { ResultsPanel } from "./ResultsPanel";

const RESULTS_PANEL_DEFAULT = 540;

const EDITOR_CLASSES = {
  content: "text-editor-foreground",
  lineNumber: "text-editor-line-number",
  activeLineNumber: "text-editor-foreground",
  activeLine: "bg-editor-active-line",
  selection: "bg-selection/60",
};

/** Run, explain, and a line that says what a press would run. */
export function QueryToolbar() {
  const empty = () => {
    const tab = activeTab();
    return tab?.kind !== "query" || tab.text().trim() === "";
  };
  const disabled = () => running() || opening() || empty();
  /** The Cypher tab in front: only Cypher can be read in the ontology's words. */
  const cypher = (): QueryTab | null => {
    const tab = activeTab();
    return tab?.kind === "query" && tab.language === "cypher" ? tab : null;
  };
  const hint = () =>
    tr(opening() ? "status_bar.opening" : running() ? "results.running" : empty() ? "workspace.empty_hint" : cypher()?.semantic() ? "workspace.semantic.hint" : "workspace.selection_hint");
  return (
    <View class="w-full flex-row items-center gap-2 border-b border-border px-3 py-2">
      <BaseButton
        onPress={runActive}
        disabled={disabled()}
        testID="run-query"
        accessibilityLabel={tr("workspace.run")}
        // The shortcut lives in the tooltip.
        tooltip={<Tooltip text={`${tr("workspace.run.tooltip")}  ${keymap.label("mod+enter")}`} />}
        class="h-7 flex-row items-center justify-center gap-1.5 rounded-md bg-primary px-2 hover:bg-primary/90 active:bg-primary/80 focus-visible:ring-2 ring-ring disabled:opacity-50 transition-colors"
      >
        <If when={running()} else={<Icon name={Play} size={14} tone="primary-foreground" />}>
          <Spinner />
        </If>
        <Text class="text-xs font-medium text-primary-foreground">{tr("workspace.run")}</Text>
      </BaseButton>
      <IconButton icon={ListTree} size="sm" label={tr("workspace.explain.tooltip")} shortcut={keymap.label("mod+e")} disabled={disabled()} onPress={explainActive} testID="explain-query" />
      <If when={cypher()}>
        {(tab) => (
          <Button
            size="sm"
            variant="ghost"
            icon={Shapes}
            label={tr("workspace.semantic")}
            selected={tab().semantic()}
            tooltip={tr("workspace.semantic.tooltip")}
            onPress={() => setSemantic(tab(), !tab().semantic())}
            testID="query-semantic"
          />
        )}
      </If>
      <View class="flex-1" />
      <Text class="text-xs text-muted-foreground" testID="query-hint">
        {hint()}
      </Text>
    </View>
  );
}

function QueryEditor(props: { tab: QueryTab; active: boolean }) {
  const tab = props.tab;
  const decorations = computed(() => highlight(tab.text(), tab.language));
  // The editor has keys of its own for these (a line below, find the selection): while it has the focus
  // they run and explain instead, and no newline is left behind.
  let unbind: (() => void) | undefined;
  const release = () => {
    unbind?.();
    unbind = undefined;
  };
  cleanup(release);
  return (
    <Editor
      ref={(editor) => editorMounted(tab, editor)}
      value={tab.text()}
      onChange={(e) => editText(tab, e.value)}
      // HawDB's Cypher shares most of its words with SQL: SQL's comments, brackets and indentation serve both.
      language="sql"
      highlighting={false}
      decorations={decorations()}
      lineNumbers
      tabSize={2}
      hardTabs={false}
      classes={EDITOR_CLASSES}
      onFocus={() => {
        release();
        unbind = keymap.bind({ "mod+enter": () => runActive(), "mod+e": () => explainActive() }, { overFocused: true, when: "always" });
      }}
      onBlur={release}
      accessibilityLabel={tr("workspace.editor.label")}
      testID={props.active ? "query-editor" : undefined}
      class="flex-1 bg-background"
    />
  );
}

export function QueryPane(props: { tab: QueryTab; active: boolean }) {
  return (
    <ResizablePanelGroup axis="vertical" class="flex-1" handleClass="h-px bg-border">
      <ResizablePanel minSize={80}>
        <QueryEditor tab={props.tab} active={props.active} />
      </ResizablePanel>
      <ResizablePanel size={RESULTS_PANEL_DEFAULT} minSize={160} maxSize={2000}>
        <ResultsPanel tab={props.tab} active={props.active} />
      </ResizablePanel>
    </ResizablePanelGroup>
  );
}
