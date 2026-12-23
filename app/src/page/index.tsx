/**
 * `.page` pages: a JSON file that lays out blocks (graph, table, card, text, findings, steps) over queries
 * and an investigation report, drawn as a tab of the workspace, with its source and review comments.
 *
 * A page is data: an agent writes it from what an investigation found, and nothing in it runs as code. Its
 * queries run on the window's graph, read-only. A filter makes a block pickable: a click on a table row or
 * a graph node picks a value, and every query that reads `$name` re-runs with it. The toolbar's source
 * toggle swaps the body for the file's text in an editor; a save reloads, and a save that no longer reads
 * as a page keeps the last working one up and says why above it.
 *
 * The Rust half is `ext/khonsugraph-native/src/page`; each open page's state is in `store.ts`.
 */
import { cleanup, effect, Text, untracked, View, type JSX } from "nsh";
import { ChartNoAxesColumn, Code, RotateCw, Save } from "nsh-icon-lucide";
import { addStrings, tr } from "../i18n";
import { graphWritten, toastError } from "../store/app";
import type { Json } from "../types";
import { Icon, IconButton, Spinner } from "../ui";
import { errorText, openStore, storeFor } from "./store";
import { PageBody } from "./View";

addStrings({
  "page.resize_row": ["调整这一行的高度", "Resize this row"],
  "page.resize_across": ["调整左右宽度", "Resize these side by side"],
  "page.finding.assumptions": ["假设", "Assumes"],
  "page.finding.conditions": ["条件", "Conditions"],
  "page.finding.derived": ["推导", "Derived"],
  "page.finding.evidence": ["证据", "Evidence"],
  "page.finding.observation": ["观察", "Observed"],
  "page.finding.path": ["路径", "Path"],
  "page.finding.unknowns": ["未知", "Not known"],
  "page.finding.values": ["值", "Values"],
  "page.report.changed": ["报告文件在写出后被改过", "The report file was changed after it was written"],
  "page.report.incomplete": ["这次调查不完整：没列出的发现不代表不存在", "This run is not complete: a finding that is not here may still exist"],
  "page.report.missing": ["报告里没有这些发现", "The report has no such findings"],
  "page.report.more": ["再显示一些（还有 {} 条）", "Show more ({} left)"],
  "page.report.none": ["这份报告没有发现。", "This report has no findings."],
  "page.report.unreadable": ["无法读取调查报告", "The investigation report could not be read"],
  "page.unsaved": ["有未保存的修改", "Unsaved changes"],
});

/** Whether `path` names a page. */
export const isSpec = (path: string) => /\.page$/i.test(path);

/** The page at `path`, filling its tab. `active` is false while another tab is in front. */
export function PageView(props: { path: string; active: boolean }): JSX.Element {
  const store = storeFor(props.path);
  store.attach();
  cleanup(() => store.detach());
  // A sync changed the graph: the page shows it as it now is.
  let seen = untracked(graphWritten);
  effect(() => {
    const now = graphWritten();
    if (now === seen) return;
    seen = now;
    setTimeout(() => store.graphWritten(), 0);
  });
  return <PageBody store={store} active={props.active} />;
}

/** The row of controls above a page: its title and path, save, source and reload. */
export function PageToolbar(props: { path: string }): JSX.Element {
  const store = () => storeFor(props.path);
  return (
    <View class="flex-row items-center gap-2 border-b border-border px-3 py-2" testID="page-toolbar">
      <Icon name={ChartNoAxesColumn} size={14} tone="muted-foreground" />
      <If when={store().spec()?.title}>
        {(title) => <Text class="shrink text-sm font-medium text-foreground line-clamp-1" testID="page-title">{title()}</Text>}
      </If>
      <Text class="min-w-0 flex-1 text-sm text-muted-foreground line-clamp-1" testID="page-path">
        {props.path}
      </Text>
      <If when={store().isDirty()}>
        <View class="h-1.5 w-1.5 rounded-full bg-warning" accessibilityLabel={tr("page.unsaved")} testID="page-dirty" />
      </If>
      <IconButton
        variant="outline"
        size="sm"
        icon={Save}
        label={tr("page.save.tooltip")}
        shortcut="⌘S"
        disabled={!store().isDirty()}
        onPress={() => savePage(props.path)}
        testID="page-save"
      />
      {/* The icon is the button's only word: the tooltip says which way it goes. */}
      <IconButton
        variant="outline"
        size="sm"
        icon={store().showingSource() ? ChartNoAxesColumn : Code}
        label={tr(store().showingSource() ? "page.source.back" : "page.source.tooltip")}
        onPress={() => store().toggleSource()}
        testID="page-source"
      />
      <If
        when={!store().running()}
        else={
          <View class="h-7 w-7 items-center justify-center rounded-md border border-border bg-background" testID="page-reloading">
            <Spinner />
          </View>
        }
      >
        <IconButton variant="outline" size="sm" icon={RotateCw} label={tr("page.reload.tooltip")} onPress={() => store().reload()} testID="page-reload" />
      </If>
    </View>
  );
}

/** Saves the page at `path` if its source was edited; a write that fails is said in a toast. */
export function savePage(path: string): void {
  openStore(path)
    ?.save()
    .catch((error) => toastError(errorText(error)));
}

/** Whether the page at `path` holds edits its file does not: its tab wears a mark. */
export const isPageDirty = (path: string): boolean => openStore(path)?.isDirty() ?? false;

/** What the page at `path` shows, for `khonsu open --state`. */
export function pageSnapshot(path: string): Json {
  return openStore(path)?.summary() ?? null;
}
