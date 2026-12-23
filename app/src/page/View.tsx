/**
 * A page's body: what is said above the blocks (a conflict, a stale run, the time zone, the picks),
 * then the blocks as the page lays them out, the one block blown up, the source, or why there is nothing to draw.
 */
import { computed, Overlay, Scroll, signal, Text, View, type JSX } from "nsh";
import { Button as BaseButton, ResizablePanel, ResizablePanelGroup, Tab, Tabs } from "nsh/base";
import { ChartNoAxesColumn, CircleX, X } from "nsh-icon-lucide";
import { page, panel } from "../canvas/palette";
import { tr, trf } from "../i18n";
import { Button, Icon, Spinner, Tooltip } from "../ui";
import { CARD_PADDING, CARD_VALUE_MAX, cardValueSize, PAGE_GAP, PANEL_RADIUS, solve, TABS_HEIGHT, type Box } from "./layout";
import { BlockPanel } from "./Panel";
import { SourceView } from "./Source";
import { pickText, type PageStore, type Block } from "./store";

/** The title bar's height: a blown-up block covers the window below it, so the window's buttons stay. */
const TITLE_BAR_HEIGHT = 40;

export function PageBody(props: { store: PageStore; active: boolean }): JSX.Element {
  const store = props.store;
  const maximizedBlock = () => store.blocks().find((block) => block.name === store.maximized()) ?? null;
  return (
    <View class="flex-1 min-h-0" style={{ backgroundColor: page() }} testID={props.active ? "page" : undefined}>
      <ConflictWarning store={store} />
      <StaleWarning store={store} />
      <If when={!store.showingSource()}>
        <Zone store={store} />
        <Picks store={store} />
      </If>
      {/* The source view stands on its own, spec error or not: the text of a broken spec is exactly
          what one opens the source to fix. */}
      <If when={!store.showingSource()} else={<SourceView store={store} active={props.active} />}>
        <If when={store.specError()} else={<Blocks store={store} maximized={maximizedBlock()} />}>
          {(error) => <SpecFailure error={error()} />}
        </If>
      </If>
    </View>
  );
}

function Blocks(props: { store: PageStore; maximized: Block | null }) {
  const store = props.store;
  return (
    <If
      when={props.maximized}
      else={
        <If
          when={store.blocks().length > 0}
          // The first run has not landed yet: loading, not empty. A spec that ran and has no blocks is
          // the empty state.
          else={<If when={store.running() || !store.loaded()} else={<Empty />}><Loading /></If>}
        >
          <Tree store={store} />
        </If>
      }
    >
      {(block) => <Maximized store={store} block={block()} />}
    </If>
  );
}

/**
 * The page's tree. It fills the tab, and scrolls once its blocks ask for more height than the tab has.
 * The edges between parts are the person's to drag.
 */
function Tree(props: { store: PageStore }) {
  const store = props.store;
  const room = signal<{ width: number; height: number } | null>(null);
  const box = computed(() => {
    const [root, now] = [store.root(), room()];
    return root && now ? solve(root, store.blocks(), store.results(), now.width - PAGE_GAP, now.height - PAGE_GAP) : null;
  });
  return (
    <Scroll
      class="flex-1 min-h-0"
      onLayout={(e) => {
        const { width, height } = e.bounds.size;
        if (room()?.width !== width || room()?.height !== height) room.set({ width, height });
      }}
      testID="page-scroll"
    >
      <If when={box()}>
        {(root) => (
          <View style={{ height: root().height + PAGE_GAP, padding: PAGE_GAP / 2 }}>
            <Part store={store} box={root()} />
          </View>
        )}
      </If>
    </Scroll>
  );
}

function Part(props: { store: PageStore; box: Box }): JSX.Element {
  const box = () => props.box;
  return (
    <If when={box().kind === "block"} else={<If when={box().kind === "stack"} else={<Split store={props.store} box={box()} />}><Stack store={props.store} box={box()} /></If>}>
      <If when={box().block}>
        {(block) => (
          <View class="flex-1 min-w-0 min-h-0" style={{ padding: PAGE_GAP / 2 }}>
            <Boxed block={block()}>
              <BlockPanel store={props.store} block={block()} cardSize={box().cardSize} />
            </Boxed>
          </View>
        )}
      </If>
    </If>
  );
}

/** A row or a column: its parts side by side or one under another, each edge a handle. */
function Split(props: { store: PageStore; box: Box }) {
  const row = () => props.box.kind === "row";
  const sizeOf = (part: Box) => (row() ? part.width : part.height);
  const total = () => props.box.children.reduce((sum, part) => sum + sizeOf(part), 0);
  return (
    // As tall as its parts and no more: what a column has over stays empty below them, as on a page.
    <View class={row() ? "flex-1 min-h-0" : ""} style={row() ? {} : { height: total() }}>
      <ResizablePanelGroup
        axis={row() ? "horizontal" : "vertical"}
        class="flex-1"
        // The gap already parts the blocks: a line across it at rest would cut the page in strips.
        // Under the pointer the handle shows itself.
        handleClass={`${row() ? "w-px" : "h-px"} bg-transparent group-hover:bg-border group-active:bg-ring`}
        handleAccessibilityLabel={tr(row() ? "page.resize_across" : "page.resize_row")}
      >
        <Each of={props.box.children} key={(part) => part.key}>
          {(part) => (
            <ResizablePanel size={sizeOf(part())} minSize={row() ? Math.min(LEAST_ACROSS, part().width) : part().least}>
              <Part store={props.store} box={part()} />
            </ResizablePanel>
          )}
        </Each>
      </ResizablePanelGroup>
    </View>
  );
}

/** The least a part of a row can be dragged to. */
const LEAST_ACROSS = 80;

/** A stack: one part at a time, behind tabs. */
function Stack(props: { store: PageStore; box: Box }) {
  const at = () => Math.min(props.store.tabs()[props.box.key] ?? 0, Math.max(props.box.children.length - 1, 0));
  const show = (ix: number) => props.store.tabs.set({ ...props.store.tabs(), [props.box.key]: ix });
  return (
    <View class="flex-1 min-w-0 min-h-0" testID={`page-stack-${props.box.key}`}>
      <Tabs orientation="horizontal" class="flex-row items-end gap-1 px-1" style={{ height: TABS_HEIGHT }} indicatorClass="bottom-0 h-[2px] bg-primary">
        <Each of={props.box.children} key={(part) => part.key}>
          {(part, ix) => (
            <Tab selected={ix() === at()} onPress={() => show(ix())} class="h-8 min-w-0 justify-center rounded-t-md px-3 hover:bg-accent" testID={`page-tab-${part().key}`}>
              <Text class={`text-sm line-clamp-1 ${ix() === at() ? "font-medium text-foreground" : "text-muted-foreground"}`}>{part().title}</Text>
            </Tab>
          )}
        </Each>
      </Tabs>
      {/* Keyed by the tab, so what one shows is not turned into the next. */}
      <Each of={props.box.children.slice(at(), at() + 1)} key={(part) => part.key}>
        {(part) => (
          <View class="flex-1 min-w-0 min-h-0">
            <Part store={props.store} box={part()} />
          </View>
        )}
      </Each>
    </View>
  );
}

/** A block's card. A text panel heads the page, on the page itself; every other block is a card of its own. */
function Boxed(props: { block: Block; children: JSX.Element }) {
  return (
    <View
      class={`flex-1 overflow-hidden ${props.block.kind === "text" ? "" : "border border-border"}`}
      style={props.block.kind === "text" ? {} : { backgroundColor: panel(), borderRadius: PANEL_RADIUS }}
    >
      {props.children}
    </View>
  );
}

/**
 * The blown-up block alone, drawn over the whole window below the title bar, so the sidebar, the tabs and
 * the rest of the page step aside. The page keeps a note where the blocks were.
 */
function Maximized(props: { store: PageStore; block: Block }) {
  const width = signal<number | null>(null);
  const size = () => (props.block.kind === "card" ? cardValueSize(props.block.card ?? "", width() === null ? null : width()! - CARD_PADDING - PAGE_GAP * 2) : CARD_VALUE_MAX);
  return (
    <View class="flex-1 items-center justify-center">
      <Text class="text-sm text-muted-foreground">{tr("page.maximized_note")}</Text>
      <Overlay
        onCancel={() => props.store.setMaximized(null)}
        style={{ position: "absolute", top: TITLE_BAR_HEIGHT, left: 0, right: 0, bottom: 0, backgroundColor: page(), padding: PAGE_GAP }}
      >
        <View class="flex-1 border-t border-border" onLayout={(e) => width.set(e.bounds.size.width)} testID="page-maximized">
          <Boxed block={props.block}>
            <BlockPanel store={props.store} block={props.block} cardSize={size()} />
          </Boxed>
        </View>
      </Overlay>
    </View>
  );
}

function SpecFailure(props: { error: string }) {
  return (
    <View class="flex-1 items-center justify-center gap-3 p-6" testID="page-spec-failed">
      <Icon name={CircleX} size={24} tone="destructive" />
      <Text class="text-sm font-medium text-foreground">{tr("page.spec_failed")}</Text>
      <Text class="max-w-96 text-center text-xs text-destructive">
        {props.error}
      </Text>
    </View>
  );
}

function Empty() {
  return (
    <View class="flex-1 items-center justify-center gap-3 p-6" testID="page-empty">
      {/* Decoration, not data: deliberately faded. */}
      <Icon name={ChartNoAxesColumn} size={24} tone="muted-foreground" class="opacity-50" />
      <Text class="text-sm text-muted-foreground">{tr("page.empty")}</Text>
    </View>
  );
}

function Loading() {
  return (
    <View class="flex-1 items-center justify-center gap-2" testID="page-loading">
      <Spinner size={20} />
      <Text class="text-sm text-muted-foreground">{tr("results.running")}</Text>
    </View>
  );
}

/** The zone the page's times are shown in, when its spec sets one. */
function Zone(props: { store: PageStore }) {
  return (
    <If when={props.store.spec()?.timezone}>
      {(zone) => (
        <Text class="border-b border-border px-3 py-1 text-xs text-muted-foreground" testID="page-zone">
          {trf("page.timezone", zone())}
        </Text>
      )}
    </If>
  );
}

function Banner(props: { title: string; detail: string; tint: string; testID: string }) {
  return (
    <View class={`gap-1 border-b border-border px-3 py-2 ${props.tint}`} testID={props.testID}>
      <Text class="text-sm font-medium text-foreground">{props.title}</Text>
      <Text class="text-xs text-muted-foreground">
        {props.detail}
      </Text>
    </View>
  );
}

/** Why what is shown is out of date, while an earlier run still draws. */
function StaleWarning(props: { store: PageStore }) {
  return <If when={props.store.staleReason()}>{(reason) => <Banner title={tr("page.not_updated")} detail={reason()} tint="bg-destructive/10" testID="page-stale" />}</If>;
}

/**
 * The file changed on disk while the buffer holds unsaved edits: said out loud, above whichever view is
 * up, until a save resolves it.
 */
function ConflictWarning(props: { store: PageStore }) {
  return (
    <If when={props.store.conflict()}>
      <Banner title={tr("page.conflict")} detail={tr("page.conflict.hint")} tint="bg-warning/10" testID="page-conflict" />
    </If>
  );
}

/** The picks in force, as chips above the blocks: each says what it narrows to and clears on a press. */
function Picks(props: { store: PageStore }) {
  const store = props.store;
  const chips = () => (store.spec()?.filters ?? []).flatMap((filter) => (store.picks()[filter.name] ? [{ filter, pick: store.picks()[filter.name] }] : []));
  return (
    <If when={chips().length > 0}>
      <View class="flex-row flex-wrap items-center gap-2 border-b border-border px-3 py-1.5" testID="page-picks">
        <Text class="text-xs text-muted-foreground">{tr("page.filter.label")}</Text>
        <Each of={chips()} key={(chip) => chip.filter.name}>
          {(chip) => (
            <BaseButton
              onPress={() => store.clearPicks(chip().filter.name)}
              tooltip={<Tooltip text={tr("page.filter.clear")} />}
              accessibilityLabel={`${chip().filter.column} = ${pickText(chip().pick)}`}
              testID={`page-pick-${chip().filter.name}`}
              class="h-6 flex-row items-center gap-1 rounded-md border border-border bg-background px-1.5 hover:bg-accent"
            >
              <Icon name={X} size={12} />
              <Text class="text-xs font-medium text-foreground">{`${chip().filter.column} = ${pickText(chip().pick)}`}</Text>
            </BaseButton>
          )}
        </Each>
        <If when={chips().length > 1}>
          <Button size="sm" variant="ghost" label={tr("page.filter.clear_all")} onPress={() => store.clearPicks()} testID="page-picks-clear" />
        </If>
      </View>
    </If>
  );
}
