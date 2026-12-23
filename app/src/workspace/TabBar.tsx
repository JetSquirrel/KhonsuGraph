/** The tab bar: a tab per query or page, each closable while another can take its place, and the menu that adds one. */
import { Scroll, signal, Text, View } from "nsh";
import { Menu, MenuItem, MenuSeparator, Tab, Tabs } from "nsh/base";
import { ChartNoAxesColumn, Plus, SquareTerminal, Waypoints, X } from "nsh-icon-lucide";
import { isPageDirty } from "../page";
import { tr, trf } from "../i18n";
import { activateTab, active, addTab, closeTab, pickPageFile, tabs, type WorkspaceTab } from "../store/workspace";
import { Icon, IconButton } from "../ui";

const ITEM = "flex-row items-center rounded-md px-2 py-1.5 hover:bg-accent focus:bg-accent";

export function TabBar() {
  const queries = () => tabs().filter((tab) => tab.kind === "query").length;
  // The last query tab stays: a page alone has nowhere to send a query.
  const closable = (tab: WorkspaceTab) => tabs().length > 1 && (tab.kind === "page" || queries() > 1);
  // A graph query wears a graph's glyph, a table query a terminal: the two read apart at a glance.
  const glyph = (tab: WorkspaceTab) => (tab.kind === "page" ? ChartNoAxesColumn : tab.language === "sql" ? SquareTerminal : Waypoints);
  const title = (tab: WorkspaceTab) => (tab.kind === "page" ? tab.title : trf("workspace.tab.default_title", tab.number));
  const menu = signal(false);
  return (
    <View class="h-9 flex-row items-center border-b border-border bg-muted/40 pr-1" testID="query-tabs">
      <Scroll horizontal scrollbar={false} class="min-w-0 shrink">
        <Tabs orientation="horizontal" accessibilityLabel={tr("workspace.tabs.label")} class="flex-row items-center" indicatorClass="bottom-0 h-0.5 bg-primary">
          <Each of={tabs()} key={(tab) => tab.id}>
            {(tab, index) => (
              <View class={`h-9 shrink-0 flex-row items-center border-r border-border ${index() === active() ? "bg-background" : ""}`}>
                <Tab
                  selected={index() === active()}
                  onPress={() => activateTab(index())}
                  class="h-9 flex-row items-center gap-1.5 pl-3 pr-2 hover:bg-accent/60 focus-visible:ring-2 ring-ring"
                  testID={`tab-${index()}`}
                >
                  <Icon name={glyph(tab())} size={14} tone="muted-foreground" />
                  <Text class={`text-xs ${index() === active() ? "font-medium text-foreground" : "text-muted-foreground"}`}>{title(tab())}</Text>
                  <If when={(() => { const t = tab(); return t.kind === "page" && isPageDirty(t.path); })()}>
                    <View class="h-1.5 w-1.5 rounded-full bg-warning" accessibilityLabel={tr("page.unsaved")} testID={`tab-dirty-${index()}`} />
                  </If>
                </Tab>
                <If when={closable(tab())}>
                  <IconButton icon={X} size="sm" tone="muted-foreground" label={tr("menu.close_tab")} onPress={() => closeTab(tab().id)} class="mr-1 h-5 w-5" testID={`close-tab-${index()}`} />
                </If>
              </View>
            )}
          </Each>
        </Tabs>
      </Scroll>
      <Menu
        open={menu()}
        onOpenChange={(e) => menu.set(e.open)}
        placement="bottom"
        align="start"
        offset={4}
        popupClass="rounded-lg border border-border bg-popover p-1 shadow-lg"
        popupStyle={{ minWidth: 200 }}
        trigger={
          <View role="button" accessibilityLabel={tr("workspace.add_tab")} testID="add-tab" class="ml-1 h-7 w-7 items-center justify-center rounded-md hover:bg-accent">
            <Icon name={Plus} size={14} />
          </View>
        }
      >
        <MenuItem class={ITEM} onSelect={() => addTab("cypher")} testID="new-cypher">
          <Text class="text-sm text-popover-foreground">{tr("workspace.new_cypher")}</Text>
        </MenuItem>
        <MenuItem class={ITEM} onSelect={() => addTab("sql")} testID="new-sql">
          <Text class="text-sm text-popover-foreground">{tr("workspace.new_sql")}</Text>
        </MenuItem>
        <MenuSeparator class="my-1 h-px bg-border" />
        <MenuItem class={ITEM} onSelect={pickPageFile} testID="open-page">
          <Text class="text-sm text-popover-foreground">{tr("workspace.open_page")}</Text>
        </MenuItem>
      </Menu>
    </View>
  );
}
