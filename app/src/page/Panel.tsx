/**
 * One block's panel: its card, text, table, graph, findings or steps, and the query on its back.
 *
 * The buttons in its top-right corner turn it over to its query, open its comment card and blow it up to
 * fill the window. They stay out of the way until the pointer is over the block, except that a block with
 * open threads keeps their count in sight.
 */
import { Clipboard, computed, Scroll, signal, Text, View, type JSX } from "nsh";
import { DataTable, Editor, TextView, type DataTableCellClass, type DataTableColumn } from "nsh/base";
import { isAvailable as desktopMenus, Menu } from "nsh/desktop";
import { ChartNoAxesColumn, CircleX, Code, Copy, Info, Maximize2, Minimize2 } from "nsh-icon-lucide";
import { GraphCanvasView, NODE_LIMIT } from "../canvas";
import { tone as toneOf } from "../canvas/palette";
import { join, tr, trf } from "../i18n";
import { addTab } from "../store/workspace";
import { Button, Icon, IconButton, Tooltip } from "../ui";
import { fitColumnWidth, sortedRows } from "../workspace/grid";
import { CommentButton } from "./Comments";
import { FindingsPanel, StepsPanel } from "./Findings";
import { CARD_INSET, PANEL_RADIUS, TABLE_ROW } from "./layout";
import { say, type PageStore, type Block, type Result } from "./store";

/** A test id made of a block's name: `page-sql-revenue`. */
export const tid = (what: string, block: string) => `page-${what}-${block}`;

export function BlockPanel(props: { store: PageStore; block: Block; cardSize: number }): JSX.Element {
  const store = props.store;
  const name = () => props.block.name;
  const shown = () => store.sqlShown().has(name());
  const isMax = () => store.maximized() === name();
  const open = () => store.openOn(name());
  const commenting = () => store.commentOpen() === name();
  /** A button that shows only under the pointer, unless `keep`. */
  const hoverOnly = (keep: boolean) => (keep ? "" : "opacity-0 group-hover:opacity-100");
  return (
    <View class="group relative flex-1 min-h-0" testID={tid("block", name())}>
      <If when={shown()} else={<BlockFace store={store} block={props.block} cardSize={props.cardSize} />}>
        <BlockQuery store={store} block={props.block} />
      </If>
      <View class="absolute top-1.5 right-2 flex-row gap-0.5">
        <View class={hoverOnly(open() > 0 || commenting())}>
          <CommentButton store={store} block={props.block} />
        </View>
        {/* Words and findings run no query: there is none to show. */}
        <If when={props.block.query !== ""}>
          <View class={`rounded-md bg-background ${hoverOnly(shown())}`}>
            <IconButton
              size="sm"
              icon={shown() ? ChartNoAxesColumn : Code}
              label={tr(shown() ? "page.sql.hide_tooltip" : "page.sql.show_tooltip")}
              onPress={() => store.toggleSql(name())}
              testID={tid("sql", name())}
            />
          </View>
        </If>
        <View class="rounded-md bg-background">
          <IconButton
            size="sm"
            icon={isMax() ? Minimize2 : Maximize2}
            label={tr(isMax() ? "page.restore_block.tooltip" : "page.maximize.tooltip")}
            onPress={() => store.toggleMaximized(name())}
            testID={tid("maximize", name())}
          />
        </View>
      </View>
    </View>
  );
}

/**
 * The query a block last ran — with the current picks applied, so it runs as it stands in a query tab — or,
 * before it has run, the query as written.
 */
function BlockQuery(props: { store: PageStore; block: Block }) {
  const store = props.store;
  const written = () => store.spec()?.queries.find((q) => q.name === props.block.query);
  const language = () => written()?.language ?? "cypher";
  const text = () => (store.statements()[props.block.query] || written()?.text || "").trim();
  return (
    // Headed as the block's face is, so turning to the query does not move the title.
    <View class="flex-1 min-h-0 gap-2 pt-3" style={{ paddingHorizontal: CARD_INSET, paddingBottom: CARD_INSET }}>
      <Text class="pr-24 text-base font-medium text-foreground line-clamp-1">{props.block.title}</Text>
      <View class="flex-row items-center gap-2">
        <IconButton size="sm" icon={Copy} label={tr("page.sql.copy")} onPress={() => void Clipboard.writeText(text())} testID={tid("sql-copy", props.block.name)} />
        <Button size="sm" variant="ghost" label={tr("page.sql.open")} onPress={() => addTab(language(), text())} testID={tid("sql-open", props.block.name)} />
      </View>
      <View class="flex-1 min-h-0 overflow-hidden rounded-(--radius) border border-border bg-muted" testID={tid("sql-text", props.block.name)}>
        <Editor
          value={text()}
          readOnly
          language={language() === "sql" ? "sql" : null}
          lineNumbers={false}
          folding={false}
          activeLine={false}
          softWrap
          scrollBeyondLastLine={false}
          fontSize={12}
          lineHeight={18}
          classes={{ content: "p-2" }}
          accessibilityLabel={tr("page.sql.show_tooltip")}
          style={{ flex: 1 }}
        />
      </View>
    </View>
  );
}

function BlockFace(props: { store: PageStore; block: Block; cardSize: number }) {
  const store = props.store;
  const block = () => props.block;
  const result = () => store.results()[block().query];
  const graph = () => store.graphOf(block());
  const isEmpty = () => {
    if (block().kind === "graph") {
      const data = graph();
      return !data || (data.nodes.length === 0 && data.edges.length === 0);
    }
    return (result()?.rows.length ?? 0) === 0;
  };
  const drawn = () => block().kind !== "table" && !block().failure && !isEmpty();
  /** What is drawn and what a click does: the words behind the info mark beside the title. */
  const subtitle = () => {
    let notice = say(block().notice);
    if (!block().failure && store.isPickable(block().name)) {
      const hint = tr("page.filter.hint");
      notice = notice ? join(notice, hint) : hint;
    }
    let counts: string | null = null;
    if (drawn()) {
      const data = graph();
      const nodes = data?.nodes.length ?? 0;
      counts = trf("page.graph.counts", nodes, data?.edges.length ?? 0);
      // Say when the picture is not the whole result: rows the page dropped, or nodes past what
      // the canvas draws.
      if (block().graphRowsCut !== null) counts = join(counts, trf("page.graph.rows_cut", block().graphRowsCut!));
      if (nodes > NODE_LIMIT) counts = join(counts, trf("canvas.truncated", NODE_LIMIT, nodes));
    }
    return counts && notice ? join(counts, notice) : (counts ?? notice);
  };
  if (block().kind === "findings") return <FindingsPanel store={store} block={block()} />;
  if (block().kind === "steps") return <StepsPanel block={block()} />;
  return (
    <If when={!(block().kind === "card" && !block().failure)} else={<Card block={block()} size={props.cardSize} />}>
      <If when={block().kind !== "text"} else={<TextPanel block={block()} />}>
        <View class="flex-1 min-h-0">
          <View class="flex-row items-center gap-1.5 pt-3 pb-1 pr-24" style={{ paddingLeft: CARD_INSET }}>
            <Text class="shrink text-base font-medium text-foreground line-clamp-1">{block().title}</Text>
            <If when={subtitle()}>
              {(text) => (
                <View tooltip={<Tooltip text={text()} />} accessibilityLabel={text()} testID={tid("info", block().name)} class="h-6 w-6 items-center justify-center">
                  <Icon name={Info} size={14} tone="muted-foreground" />
                </View>
              )}
            </If>
          </View>
          <View class="flex-1 min-h-0">
            <If
              when={say(block().failure)}
              else={
                <If
                  when={block().kind === "table"}
                  else={
                    <If when={isEmpty() ? null : store.canvasOf(block().name)} else={<EmptyPanel />}>
                      {(canvas) => <GraphCanvasView canvas={canvas()} class="flex-1" />}
                    </If>
                  }
                >
                  <If when={result()} else={<EmptyPanel />}>
                    {(shown) => <BlockTable store={store} block={block()} result={shown()} />}
                  </If>
                </If>
              }
            >
              {(message) => (
                // A short panel (a card's row) scrolls to the end of a long message rather than cut it.
                <Scroll class="flex-1 min-h-0" contentClass="p-3">
                  <View class="flex-row gap-2 rounded-(--radius) border border-destructive/40 bg-destructive/10 p-3" testID={tid("error", block().name)}>
                    <Icon name={CircleX} size={16} tone="destructive" />
                    <View class="flex-1 gap-1">
                      <Text class="text-sm font-medium text-foreground">{tr("page.block_failed")}</Text>
                      <Text class="text-xs text-destructive">
                        {message()}
                      </Text>
                    </View>
                  </View>
                </Scroll>
              )}
            </If>
          </View>
        </View>
      </If>
    </If>
  );
}

/** Room a title spends on its sort button. */
const SORT_BUTTON = 18;
/** The grid's look, as the workspace's results grid has it. */
const TABLE_CLASSES = {
  headerCell: "px-[10px] font-mono font-bold",
  cell: "px-[10px] font-mono",
};
const HEADER_HEIGHT = 28;

/**
 * The table a `table` block draws: the query's own columns, numeric ones right-aligned, no row numbers —
 * the results grid minus everything a page does not need. A row selected, by click or by the arrow
 * keys, is a pick when a filter names the block.
 */
function BlockTable(props: { store: PageStore; block: Block; result: Result }) {
  const store = props.store;
  const result = () => props.result;
  const state = () => store.tableOf(props.block);
  const height = signal(0);

  const columns = computed<DataTableColumn[]>(() =>
    result().columns.map((column, ix) => ({
      key: `c${ix}`,
      title: column.name,
      // The header also holds the sort button beside its name.
      width: fitColumnWidth(column.name, result().rows, ix, SORT_BUTTON),
      align: column.kind === "numeric" ? ("end" as const) : ("start" as const),
      sortable: true,
    })),
  );
  /** The result's rows in the order shown: the query's own until a header sorts it. */
  const order = computed(() => {
    const sort = state()?.sort() ?? null;
    const col = sort ? Number(sort.key.slice(1)) : 0;
    return sortedRows(result().rows, col, sort ? (sort.direction ?? "ascending") : null, result().columns[col]?.kind === "numeric");
  });
  const data = computed(() => order().map((ix) => result().rows[ix]));
  const nulls = computed(() => {
    const out: DataTableCellClass[] = [];
    data().forEach((row, r) => row.forEach((cell, c) => cell === "NULL" && out.push({ row: r, column: c, class: "text-muted-foreground" })));
    return out;
  });
  /** The selected row where it shows now: a pick is a row, not a position, so a sort moves it along. */
  const selection = () => {
    const selected = state()?.selected() ?? null;
    if (selected === null) return null;
    const at = order().indexOf(selected);
    return at < 0 ? null : { row: at };
  };
  // Stripes only once the rows fill the panel: on a short table they read as rows of nothing.
  const overflows = () => height() > 0 && HEADER_HEIGHT + result().rows.length * (TABLE_ROW - 4) > height();
  const copy = (text: string) => void Clipboard.writeText(text);

  return (
    <View class="flex-1 min-h-0">
      <If when={result().truncated}>
        <Text class="bg-warning/15 px-3 py-1 text-xs text-foreground" testID={tid("truncated", props.block.name)}>
          {trf("results.truncated", result().rows.length)}
        </Text>
      </If>
      <View class="flex-1 min-h-0" onLayout={(e) => height.set(e.bounds.size.height)}>
        <DataTable
          columns={columns()}
          data={data()}
          cellClasses={nulls()}
          classes={TABLE_CLASSES}
          sort={state()?.sort() ?? null}
          onSortChange={(e) => state()?.sort.set(e.sort)}
          selection={selection()}
          onSelectionChange={(e) => {
            const row = e.selection?.row;
            const source = row == null ? null : (order()[row] ?? null);
            state()?.selected.set(source);
            if (source !== null) store.pickRow(props.block.name, source, false);
          }}
          onContextMenu={(e) => {
            if (!desktopMenus || e.row == null) return;
            const row = data()[e.row];
            if (!row) return;
            const column = e.column != null && e.column < columns().length ? e.column : null;
            void Menu.popup(
              [
                column !== null && { label: tr("page.table.copy_cell"), onSelect: () => copy(row[column] ?? "") },
                // Tab-separated, as a spreadsheet pastes a row; a column one cell a line, in the order shown.
                { label: tr("page.table.copy_row"), onSelect: () => copy(row.join("\t")) },
                column !== null && { label: tr("page.table.copy_column"), onSelect: () => copy(data().map((r) => r[column] ?? "").join("\n")) },
              ],
              { x: e.x, y: e.y },
            );
          }}
          stripe={overflows()}
          columnSelectable={false}
          movableColumns={false}
          fontSize={13}
          rowHeight={TABLE_ROW - 4}
          headerHeight={HEADER_HEIGHT}
          accessibilityLabel={props.block.title}
          testID={tid("table", props.block.name)}
          style={{ flex: 1 }}
        />
      </View>
    </View>
  );
}

/**
 * A card: its title over its one value, large. What was dropped to get to one value — the rows past the
 * first — is said under it, small.
 */
function Card(props: { block: Block; size: number }) {
  const tone = () => (props.block.tone ? toneOf(props.block.tone) : null);
  return (
    <View
      class="flex-1 justify-center gap-1 overflow-hidden py-3"
      testID={tid("card", props.block.name)}
      // A toned card says so across its top, the way a status strip does; the label underneath says
      // what the colour means. The strip bends with the card's corners, just inside its border.
      style={{
        paddingHorizontal: CARD_INSET,
        ...(tone() ? { borderTopWidth: 3, borderTopColor: tone()!.rule, borderTopLeftRadius: PANEL_RADIUS - 1, borderTopRightRadius: PANEL_RADIUS - 1 } : {}),
      }}
    >
      <Text class="text-sm text-muted-foreground line-clamp-1">{props.block.title}</Text>
      {/* A number is never ellipsized while a smaller size fits it: `11,439,7…` reads as a different
          number. Regular weight: the size already makes it the headline. */}
      <Text
        class="font-normal line-clamp-1"
        testID={tid("value", props.block.name)}
        style={{ fontSize: props.size, lineHeight: props.size * 1.25, ...(tone() ? { color: tone()!.ink } : {}) }}
      >
        {props.block.card ?? ""}
      </Text>
      <If when={props.block.note}>{(note) => <Text class="text-xs text-muted-foreground line-clamp-1">{note()}</Text>}</If>
      <If when={say(props.block.notice)}>{(notice) => <Text class="text-xs text-muted-foreground line-clamp-1">{notice()}</Text>}</If>
    </View>
  );
}

const TEXT_CLASSES = {
  root: "text-base text-muted-foreground",
  paragraph: "text-base text-muted-foreground",
  link: "text-primary underline",
  code: "font-mono text-sm bg-muted rounded px-1",
};

/**
 * A `text` panel: a heading and the words under it, as Markdown, left-aligned like the cards' labels so
 * a page's sections read down one edge.
 */
function TextPanel(props: { block: Block }) {
  return (
    // Inset to the cards' content, so the heading and the card labels under it start on one edge.
    <View class="flex-1 justify-center gap-1 overflow-hidden py-3" style={{ paddingHorizontal: CARD_INSET + 1 }} testID={tid("text", props.block.name)}>
      <If when={props.block.title !== ""}>
        <Text class="text-2xl font-medium text-foreground line-clamp-1">{props.block.title}</Text>
      </If>
      <If when={props.block.text}>{(text) => <TextView markdown={text()} classes={TEXT_CLASSES} links="open" selectable />}</If>
    </View>
  );
}

/** The block body when no rows or graph elements were returned. */
function EmptyPanel() {
  return (
    <View class="flex-1 items-center justify-center gap-2 p-4">
      <Icon name={ChartNoAxesColumn} size={24} tone="muted-foreground" class="opacity-50" />
      <Text class="text-center text-sm font-medium text-foreground">{tr("page.empty_rows")}</Text>
    </View>
  );
}
