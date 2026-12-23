/**
 * The menu bar and the keyboard shortcuts. The menu follows the language and the state it shows, so it is
 * set again whenever either changes.
 */
import { effect, keymap } from "nsh";
import { isAvailable as desktop, Menu, openPath, type MenuItem } from "nsh/desktop";
import { tr } from "../i18n";
import { openMarketplace } from "../marketplace";
import { call, NativeError } from "../native";
import { openAddSource } from "../sources";
import { graph, pickGraph, readOnly, toastError, toggleSidebar } from "../store/app";
import { activateTab, addTab, closeActiveTab, cycleTab, explainActive, pickPageFile, runActive, saveActivePage } from "../store/workspace";
import { pickInvestigation } from "./investigation";
import { zoomIn, zoomOut, zoomReset } from "./scale";
import { checkForUpdates, toggleUpdateAtLaunch, updateAtLaunch } from "./update";
import { showWindow } from "./window";
import "./strings";

/** Opens the folder the log and the crash reports are kept in. */
export function openLogs() {
  call<string>("shell.logsDir")
    .then((dir) => openPath(dir))
    .catch((error) => toastError((error as NativeError).message));
}

/** The Open/New graph dialog, in a window to show it: the menu bar outlives a closed one. */
function askForGraph(create: boolean) {
  showWindow();
  pickGraph(create);
}

/** A data source can only be added to a graph open for writing. */
function addSource() {
  if (graph() !== null && !readOnly()) openAddSource();
}

type Items = (MenuItem | null | undefined | false)[];

/** The menu bar as it stands now: reads the language and what the items show. */
export function applicationMenu(): Items {
  const separator: MenuItem = { type: "separator" };
  return [
    {
      label: "KhonsuGraph",
      submenu: [
        { label: tr("menu.check_updates"), onSelect: checkForUpdates },
        { label: tr("menu.check_updates_at_launch"), checked: updateAtLaunch(), onSelect: toggleUpdateAtLaunch },
        separator,
        { label: tr("menu.open_logs"), onSelect: openLogs },
        separator,
        { role: "quit", label: tr("menu.quit") },
      ],
    },
    {
      label: tr("menu.file"),
      submenu: [
        { label: tr("title_bar.open_graph"), shortcut: "mod+o", onSelect: () => askForGraph(false) },
        { label: tr("title_bar.new_graph"), shortcut: "mod+n", onSelect: () => askForGraph(true) },
        { label: tr("sources.add"), onSelect: addSource },
        { label: tr("shell.menu.marketplace"), onSelect: openMarketplace },
        { label: tr("workspace.open_page"), onSelect: pickPageFile },
        { label: tr("investigation.open"), onSelect: () => void pickInvestigation() },
        separator,
        { label: tr("workspace.new_cypher"), shortcut: "mod+t", onSelect: () => addTab("cypher") },
        { label: tr("workspace.new_sql"), shortcut: "mod+shift+t", onSelect: () => addTab("sql") },
        { label: tr("menu.close_tab"), shortcut: "mod+w", onSelect: closeActiveTab },
        { label: tr("menu.next_tab"), shortcut: "ctrl+tab", onSelect: () => cycleTab(true) },
        { label: tr("menu.previous_tab"), shortcut: "ctrl+shift+tab", onSelect: () => cycleTab(false) },
      ],
    },
    {
      label: tr("menu.edit"),
      submenu: [
        { role: "undo", label: tr("menu.undo") },
        { role: "redo", label: tr("menu.redo") },
        separator,
        { role: "cut", label: tr("menu.cut") },
        { role: "copy", label: tr("menu.copy") },
        { role: "paste", label: tr("menu.paste") },
        { role: "selectAll", label: tr("menu.select_all") },
      ],
    },
    {
      label: tr("menu.query"),
      submenu: [
        { label: tr("workspace.run"), shortcut: "mod+enter", onSelect: runActive },
        { label: tr("workspace.explain"), shortcut: "mod+e", onSelect: explainActive },
      ],
    },
    {
      label: tr("menu.view"),
      submenu: [
        { label: tr("menu.toggle_sidebar"), shortcut: "mod+b", onSelect: toggleSidebar },
        separator,
        { label: tr("menu.zoom_in"), shortcut: "mod+plus", onSelect: zoomIn },
        { label: tr("menu.zoom_out"), shortcut: "mod+minus", onSelect: zoomOut },
        { label: tr("menu.zoom_reset"), shortcut: "mod+0", onSelect: zoomReset },
      ],
    },
  ];
}

/** Each menu item's shortcut and what it does, from the menu itself: bound as keys where no menu bar carries them. */
function menuShortcuts(items: Items, found: Record<string, () => void> = {}): Record<string, () => void> {
  for (const item of items) {
    if (!item || !("label" in item || "role" in item)) continue;
    const entry = item as Exclude<MenuItem, { type: "separator" }>;
    if (entry.shortcut && entry.onSelect) found[entry.shortcut] = entry.onSelect;
    if (entry.submenu) menuShortcuts([...entry.submenu], found);
  }
  return found;
}

/** Installs the menu bar and the shortcuts. Called once, as the window starts. */
export function installMenus() {
  if (desktop) effect(() => Menu.setApplicationMenu(applicationMenu()));
  // Without a menu bar its shortcuts are plain key bindings: the same keys do the same things.
  else keymap.bind(menuShortcuts(applicationMenu()), { when: "always" });

  // What has no menu item. ⌘S saves the page in front; ⌘1 to ⌘8 bring that tab forward, ⌘9 the last one.
  keymap.bind("mod+s", saveActivePage, { when: "always" });
  keymap.bind("mod+shift+plus", zoomIn, { when: "always" });
  for (let n = 1; n <= 9; n++) keymap.bind(`mod+${n}`, () => activateTab(n === 9 ? Number.MAX_SAFE_INTEGER : n - 1), { when: "always" });
}
