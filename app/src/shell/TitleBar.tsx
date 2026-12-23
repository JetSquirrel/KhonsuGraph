/**
 * Title bar: sidebar toggle, Home and the Open menu on the left, the open graph in the middle, and the New
 * menu, Command line & AI, language, size and theme on the right.
 */
import { Image, keymap, Text, View } from "nsh";
import { TitleBar as BaseTitleBar } from "nsh/base";
import { ALargeSmall, Bot, FolderOpen, Moon, PanelLeftClose, PanelLeftOpen, Plus, Sun } from "nsh-icon-lucide";
import logo from "../../assets/logo.png";
import { language, setLanguage, tr } from "../i18n";
import { openAddSource } from "../sources";
import { closeGraph, graph, openGraph, opening, pickGraph, readOnly, setHome, setThemeMode, sidebarCollapsed, themeMode, toggleSidebar } from "../store/app";
import { addTab, pickPageFile } from "../store/workspace";
import { Button, Icon, IconButton, Spinner, Tooltip } from "../ui";
import { pickInvestigation } from "./investigation";
import { PopMenu, type PopMenuItem } from "./PopMenu";
import { openSetup } from "./SetupDialog";
import { design, setUiSize, UI_SIZES, uiSize } from "./scale";

/**
 * Everything that opens or works on what is open: graphs, pages and investigations, then the open
 * graph's own actions. Items carry no icons, so their text lines up.
 */
function openMenuItems(): PopMenuItem[] {
  const open = graph();
  const items: PopMenuItem[] = [{ id: "open-graph", label: tr("title_bar.open_graph"), onSelect: () => pickGraph(false) }];
  if (open) items.push({ id: "open-page", label: tr("workspace.open_page"), onSelect: pickPageFile });
  items.push({ id: "open-investigation", label: tr("investigation.open"), onSelect: () => void pickInvestigation() });
  if (open) {
    if (!open.readOnly) items.push({ id: "add-source", label: tr("sources.add"), separated: true, onSelect: openAddSource });
    items.push({
      id: "reopen",
      label: tr(open.readOnly ? "title_bar.reopen_writable" : "title_bar.reopen_read_only"),
      separated: open.readOnly,
      onSelect: () => void openGraph(open.path, { readOnly: !open.readOnly }),
    });
    items.push({ id: "close-graph", label: tr("title_bar.close_graph"), separated: true, onSelect: () => void closeGraph() });
  }
  return items;
}

/** Everything that makes something new: a graph, and with one open, a query of either language. */
function newMenuItems(): PopMenuItem[] {
  const items: PopMenuItem[] = [{ id: "new-graph", label: tr("title_bar.new_graph"), onSelect: () => pickGraph(true) }];
  if (graph()) {
    items.push({ id: "new-cypher", label: tr("workspace.new_cypher"), separated: true, onSelect: () => addTab("cypher") });
    items.push({ id: "new-sql", label: tr("workspace.new_sql"), onSelect: () => addTab("sql") });
  }
  return items;
}

const sizeMenuItems = (): PopMenuItem[] =>
  UI_SIZES.map((size) => ({ id: `size-${size}`, label: tr(`ui_size.${size}`), checked: size === uiSize(), onSelect: () => setUiSize(size) }));

export function TitleBar() {
  return (
    <BaseTitleBar class="h-10 items-center gap-1 border-b border-border bg-background px-2">
      <IconButton
        size="sm"
        icon={sidebarCollapsed() ? PanelLeftOpen : PanelLeftClose}
        label={tr(sidebarCollapsed() ? "sidebar.expand" : "sidebar.collapse")}
        shortcut={keymap.label("mod+b")}
        onPress={toggleSidebar}
        testID="toggle-sidebar"
      />
      <Button size="sm" variant="ghost" label={tr("home.title")} onPress={() => setHome(true)} testID="go-home" />
      <PopMenu
        testID="open-menu"
        items={openMenuItems}
        trigger={(open) => (
          <View class={`h-7 flex-row items-center gap-1.5 rounded-md px-2 hover:bg-accent ${open ? "bg-accent" : ""}`} role="button" accessibilityLabel={tr("title_bar.open")}>
            <If when={opening()} else={<Icon name={FolderOpen} size={14} />}>
              <Spinner />
            </If>
            <Text class="text-xs font-medium text-foreground">{tr("title_bar.open")}</Text>
          </View>
        )}
      />
      <View class="flex-1" />
      <View class="min-w-0 shrink flex-row items-center gap-2">
        <Image src={logo} class="rounded-sm" style={{ width: design(18), height: design(18) }} />
        <Text class="text-sm font-semibold text-foreground">KhonsuGraph</Text>
        <If when={graph()}>
          {(info) => (
            <View class="min-w-0 shrink" tooltip={<Tooltip text={info().path} />} testID="graph-path">
              <Text class="text-sm text-muted-foreground line-clamp-1">{`— ${info().name}`}</Text>
            </View>
          )}
        </If>
        <If when={readOnly()}>
          <View class="rounded-md border border-border px-1.5" testID="read-only-badge">
            <Text class="text-xs text-muted-foreground">{tr("title_bar.read_only")}</Text>
          </View>
        </If>
      </View>
      <View class="flex-1" />
      <PopMenu
        testID="new-menu"
        align="end"
        items={newMenuItems}
        trigger={(open) => (
          <View class={`size-7 items-center justify-center rounded-md hover:bg-accent ${open ? "bg-accent" : ""}`} role="button" accessibilityLabel={tr("title_bar.new")} tooltip={<Tooltip text={tr("title_bar.new")} />}>
            <Icon name={Plus} size={14} />
          </View>
        )}
      />
      <IconButton size="sm" icon={Bot} label={tr("setup.title")} onPress={openSetup} testID="setup" />
      <View tooltip={<Tooltip text={tr("title_bar.toggle_language")} />}>
        <Button
          size="sm"
          variant="ghost"
          class="w-8 px-0"
          label={language() === "zh" ? "EN" : "中"}
          accessibilityLabel={tr("title_bar.toggle_language")}
          onPress={() => setLanguage(language() === "zh" ? "en" : "zh")}
          testID="toggle-language"
        />
      </View>
      <PopMenu
        testID="ui-size"
        align="end"
        items={sizeMenuItems}
        trigger={(open) => (
          <View class={`size-7 items-center justify-center rounded-md hover:bg-accent ${open ? "bg-accent" : ""}`} role="button" accessibilityLabel={tr("title_bar.ui_size")} tooltip={<Tooltip text={tr("title_bar.ui_size")} />}>
            <Icon name={ALargeSmall} size={14} />
          </View>
        )}
      />
      <IconButton
        size="sm"
        icon={themeMode() === "dark" ? Sun : Moon}
        label={tr("title_bar.toggle_theme")}
        onPress={() => setThemeMode(themeMode() === "dark" ? "light" : "dark")}
        testID="toggle-theme"
      />
    </BaseTitleBar>
  );
}
