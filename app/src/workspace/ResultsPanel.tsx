/**
 * One query tab's results: a grid, the graph canvas when the result holds nodes or relationships, and the
 * plan. Errors are shown as HawDB reported them, with the position it named.
 */
import { Clipboard, computed, Scroll, Text, View, type JSX } from "nsh";
import { DataTable, type DataTableCellClass, type DataTableColumn } from "nsh/base";
import { FileDialog, isAvailable as desktopMenus, Menu } from "nsh/desktop";
import { CircleX, Copy, Download, X } from "nsh-icon-lucide";
import { GraphCanvasView } from "../canvas";
import { formatDuration, tr, trf } from "../i18n";
import { call } from "../native";
import { EmptyGraphPrompt } from "../sources";
import { readOnly, schema, toast, toastError } from "../store/app";
import type { QueryTab } from "../store/workspace";
import type { Meaning } from "../types";
import { Button, Icon, IconButton, Spinner, TextField } from "../ui";
import { fitColumnWidth, isNumericColumn, sortedRows } from "./grid";
import { hasGraph, type QueryFailure, type RanResult, type ResultView } from "./results";

/** Room a title spends on its sort button. */
const SORT_BUTTON = 18;
const TABLE_CLASSES = {
  headerCell: "px-[10px] font-mono font-bold",
  cell: "px-[10px] font-mono",
  rowHeader: "text-muted-foreground font-mono",
};

/** What a query in the ontology's words was read as: each name and the labels or types it became, else the statement. */
export function ranAs(meaning: Meaning): string {
  const replaced = meaning.replacements.map((r) => `${r.written} → ${r.became.join(r.kind === "type" ? " | " : ", ")}`);
  return trf("results.semantic", replaced.length > 0 ? replaced.join(" · ") : meaning.statement);
}

function copy(text: string) {
  void Clipboard.writeText(text);
  toast(tr("results.copied"));
}

export function ResultsPanel(props: { tab: QueryTab; active: boolean }): JSX.Element {
  const tab = props.tab;
  const results = tab.results;
  /** Test ids go to the tab in front only: the others are drawn too, hidden behind it. */
  const tid = (id: string) => (props.active ? id : undefined);

  const rows = (): RanResult | null => {
    const content = results.content();
    return content.kind === "rows" ? content.result : null;
  };
  const view = () => results.view();

  const numeric = computed(() => {
    const result = rows();
    return result ? result.columns.map((_, ix) => isNumericColumn(result.rows, ix)) : [];
  });

  const columns = computed<DataTableColumn[]>(() => {
    const result = rows();
    if (!result) return [];
    return result.columns.map((name, ix): DataTableColumn => ({
      key: `c${ix}`,
      title: name,
      width: fitColumnWidth(name, result.cells, ix, SORT_BUTTON),
      // Right-aligned when what the person sees first is numbers.
      align: result.rows.slice(0, 50).every((row) => row[ix] === null || typeof row[ix] === "number" || typeof row[ix] === "bigint") ? "end" : "start",
      sortable: true,
    }));
  });

  /** The rows shown, as indexes of the result's: those the filter keeps, in the sort's order. */
  const visible = computed(() => {
    const result = rows();
    if (!result) return [];
    const sort = results.sort();
    const col = sort ? Number(sort.key.slice(1)) : 0;
    const order = sortedRows(result.cells, col, sort ? (sort.direction ?? "ascending") : null, numeric()[col] ?? false);
    const needle = results.filter().trim().toLowerCase();
    if (needle === "") return order;
    return order.filter((ix) => result.cells[ix].some((cell) => cell.toLowerCase().includes(needle)));
  });

  const data = computed(() => {
    const result = rows();
    return result ? visible().map((ix) => result.cells[ix]) : [];
  });

  /** A `NULL` is quieter than a value. */
  const nulls = computed(() => {
    const out: DataTableCellClass[] = [];
    data().forEach((row, r) => row.forEach((cell, c) => cell === "NULL" && out.push({ row: r, column: c, class: "text-muted-foreground" })));
    return out;
  });

  const summary = () => {
    const result = rows();
    if (!result) return null;
    if (view() === "table" && results.filter().trim() !== "") return trf("results.filtered_rows", visible().length, result.rows.length);
    return result.truncated ? trf("results.rows_truncated", result.rows.length, result.row_count) : trf("results.rows", result.row_count);
  };

  const exportCsv = async () => {
    try {
      const directory = await call<string>("workspace.exportDir");
      const path = await FileDialog.saveFile({ fileName: "result.csv", directory, filters: [{ name: "CSV", extensions: ["csv"] }] });
      if (!path) return;
      await call("query.exportCsv", { keep: tab.id, path });
      toast(trf("results.exported", path));
    } catch (error) {
      toastError(error instanceof Error ? error.message : String(error));
    }
  };

  const switchTo = (target: ResultView, label: () => string, enabled: () => boolean) => (
    <Button
      size="sm"
      variant={view() === target ? "primary" : "ghost"}
      label={label()}
      disabled={!enabled()}
      selected={view() === target}
      onPress={() => results.view.set(target)}
      testID={tid(`view-${target}`)}
    />
  );

  const emptyGraph = () => {
    const s = schema();
    return s !== null && s.labels.length === 0 && s.relationship_types.length === 0 && s.tables.length === 0 && !readOnly();
  };
  const kind = () => results.content().kind;
  const showBar = () => kind() === "rows" || kind() === "plan";
  const graphCount = () => rows()?.graph?.nodes.length;

  return (
    <View class="min-h-0 flex-1 bg-background" testID={tid("results")}>
      <If when={showBar()}>
        <View class="flex-row flex-wrap items-center gap-1 border-b border-border px-2 py-1">
          {switchTo("table", () => tr("results.table"), () => rows() !== null)}
          {switchTo("graph", () => (graphCount() !== undefined ? `${tr("results.graph")} · ${graphCount()}` : tr("results.graph")), () => hasGraph(results.content()))}
          {switchTo("plan", () => tr("results.plan"), () => kind() === "plan")}
          <View class="w-3" />
          <If when={view() === "table" && rows() !== null}>
            <View class="flex-row items-center" style={{ width: 220 }}>
              <TextField
                value={results.filter()}
                onChange={(value) => results.filter.set(value)}
                placeholder={tr("results.filter")}
                size="sm"
                class="h-7 flex-1"
                testID={tid("results-filter")}
                accessibilityLabel={tr("results.filter")}
              />
              <If when={results.filter() !== ""}>
                <IconButton icon={X} size="sm" tone="muted-foreground" label={tr("results.clear_filter")} onPress={() => results.filter.set("")} testID={tid("results-filter-clear")} />
              </If>
            </View>
          </If>
          <If when={summary()}>
            {(text) => (
              <Text class="text-xs text-muted-foreground" testID={tid("results-summary")}>
                {text()}
              </Text>
            )}
          </If>
          <If when={rows()}>{(result) => <Text class="ml-2 text-xs text-muted-foreground">{formatDuration(result().elapsed_ms)}</Text>}</If>
          <View class="flex-1" />
          <If when={rows() !== null}>
            <IconButton icon={Download} size="sm" label={tr("results.export_csv_hint")} onPress={() => void exportCsv()} testID={tid("export-csv")} />
          </If>
        </View>
      </If>
      <View class="min-h-0 flex-1">
        <If when={kind() === "empty"}>
          <If
            when={emptyGraph()}
            else={
              <View class="flex-1 items-center justify-center">
                <Text class="text-muted-foreground" testID={tid("results-empty")}>
                  {tr("results.empty")}
                </Text>
              </View>
            }
          >
            <EmptyGraphPrompt />
          </If>
        </If>
        <If when={kind() === "running"}>
          <View class="flex-1 items-center justify-center gap-2" testID={tid("results-running")}>
            <Spinner size={18} />
            <Text class="text-sm text-muted-foreground">{tr("results.running")}</Text>
          </View>
        </If>
        <If when={results.content().kind === "error" ? (results.content() as { error: QueryFailure }).error : null}>{(error) => <ErrorCard error={error()} tid={tid} />}</If>
        <If when={results.content().kind === "plan" ? (results.content() as { plan: string }).plan : null}>
          {(plan) => (
            <Scroll class="flex-1" testID={tid("plan")}>
              <Scroll horizontal>
                <View class="p-3">
                  <Each of={plan().split("\n")}>
                    {(line) => (
                      <Text class="font-mono text-sm text-foreground select-text" style={{ numberOfLines: 1 }}>
                        {line() || " "}
                      </Text>
                    )}
                  </Each>
                </View>
              </Scroll>
            </Scroll>
          )}
        </If>
        {/* The canvas stays drawn once there are rows, hidden behind the table: its layout and selection last. */}
        <If when={rows() !== null}>
          <View class={`min-h-0 flex-1 ${view() === "graph" ? "" : "hidden"}`}>
            <GraphCanvasView canvas={results.canvas} class="flex-1" />
          </View>
        </If>
        <If when={rows() !== null && view() !== "graph"}>
          <View class="min-h-0 flex-1">
            <If when={rows()?.semantic}>
              {(meaning) => (
                <Text class="border-b border-border px-3 py-1 font-mono text-xs text-muted-foreground line-clamp-2" testID={tid("results-semantic")}>
                  {ranAs(meaning())}
                </Text>
              )}
            </If>
            <If when={rows()?.truncated}>
              <Text class="bg-warning/10 px-3 py-1 text-xs text-foreground" testID={tid("results-truncated")}>
                {trf("results.truncated", rows()?.rows.length ?? 0)}
              </Text>
            </If>
            <If when={rows()?.rows.length === 0}>
              <View class="flex-1 items-center justify-center gap-2 p-4">
                <Text class="text-center font-semibold text-foreground">{tr("results.no_rows")}</Text>
                <Text class="text-center text-sm text-muted-foreground">{tr("results.no_rows_hint")}</Text>
              </View>
            </If>
            <If when={(rows()?.rows.length ?? 0) > 0 && visible().length === 0}>
              <View class="flex-1 items-center justify-center gap-2 p-4">
                <Text class="text-center font-semibold text-foreground">{tr("results.no_matches")}</Text>
                <Text class="text-center text-sm text-muted-foreground">{tr("results.no_matches_hint")}</Text>
                <Button variant="outline" size="sm" label={tr("results.clear_filter")} onPress={() => results.filter.set("")} testID={tid("clear-result-filter")} />
              </View>
            </If>
            <If when={visible().length > 0}>
              <DataTable
                columns={columns()}
                data={data()}
                cellClasses={nulls()}
                classes={TABLE_CLASSES}
                sort={results.sort()}
                onSortChange={(e) => results.sort.set(e.sort)}
                onDoublePress={(e) => {
                  const { row, column } = e.target;
                  const text = row != null && column != null ? data()[row]?.[column] : undefined;
                  if (text !== undefined) copy(text);
                }}
                onContextMenu={(e) => {
                  const row = e.row != null ? data()[e.row] : undefined;
                  if (!row || !desktopMenus) return;
                  void Menu.popup([{ label: tr("results.copy_row"), onSelect: () => void Clipboard.writeText(row.join("\t")) }], { x: e.x, y: e.y });
                }}
                rowHeader
                stripe
                columnSelectable={false}
                movableColumns={false}
                fontSize={13}
                rowHeight={26}
                accessibilityLabel={tr("results.table")}
                testID={tid("results-table")}
                style={{ flex: 1 }}
              />
            </If>
          </View>
        </If>
      </View>
    </View>
  );
}

function ErrorCard(props: { error: QueryFailure; tid: (id: string) => string | undefined }) {
  const position = () => {
    const { line, column } = props.error;
    if (line !== undefined && column !== undefined) return trf("results.error_at", line, column);
    if (line !== undefined) return trf("results.error_line", line);
    return null;
  };
  const text = () => `${props.error.kind}${position() ? ` — ${position()}` : ""}\n${props.error.message}`;
  return (
    <View class="m-3 gap-1 rounded-md border border-destructive bg-destructive/5 p-3" testID={props.tid("query-error")}>
      <View class="flex-row items-center gap-2">
        <Icon name={CircleX} size={14} tone="destructive" />
        <Text class="font-semibold text-foreground">{props.error.kind}</Text>
        <If when={position()}>{(where) => <Text class="text-muted-foreground">{where()}</Text>}</If>
        <View class="flex-1" />
        <IconButton icon={Copy} size="sm" label={tr("results.copy_error")} onPress={() => copy(text())} testID={props.tid("copy-query-error")} />
      </View>
      <Text class="font-mono text-sm text-foreground select-text">{props.error.message}</Text>
    </View>
  );
}
