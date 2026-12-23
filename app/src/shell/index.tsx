/**
 * The window around the workspace: title bar, status bar, home page, the Open/New graph dialog, the
 * Command line & AI dialog, the menu bar and shortcuts, updates, and `khonsu` commands reaching the window.
 */
import { revealPath, Application } from "nsh/desktop";
import { View, type JSX } from "nsh";
import { tr, trf } from "../i18n";
import { callSync } from "../native";
import { toast } from "../store/app";
import { openPage } from "../store/workspace";
import { boot } from "./boot";
import { GraphDialog } from "./GraphDialog";
import { installMenus } from "./menus";
import { startRemote } from "./remote";
import { SetupDialog } from "./SetupDialog";
import { startUpdates } from "./update";
import { afterStartup, showWindow } from "./window";

export { TitleBar } from "./TitleBar";
export { StatusBar } from "./StatusBar";
export { Home } from "./Home";
export { browseQuery, graphSampleQuery, overviewLabels, sampleForLabel } from "./queries";
export { GraphDialog } from "./GraphDialog";
export { openSetup, SetupDialog } from "./SetupDialog";
export { applicationMenu, openLogs } from "./menus";
export { pickInvestigation, reopenInvestigation } from "./investigation";
export { answer as answerRemote } from "./remote";
export { design, largerSize, setUiSize, smallerSize, uiSize, uiSizeFromCode, zoomIn, zoomOut, zoomReset, type UiSize } from "./scale";
export { startupDone, windowOpen } from "./window";
export { checkForUpdates, restartToUpdate, toggleUpdateAtLaunch, updateAtLaunch, updateStatus, type UpdateStatus } from "./update";

/** The shell's dialogs (Open/New graph, Command line & AI); mounted once by the window. */
export function ShellHost(): JSX.Element {
  return (
    <View>
      <GraphDialog />
      <SetupDialog />
    </View>
  );
}

let started = false;

/** Installs the menu bar and the keyboard shortcuts, and starts what runs for the window's life. Called once. */
export function startShell(): void {
  if (started) return;
  started = true;
  installMenus();
  startRemote();
  startUpdates();
  // A .page file opened from the Finder or Explorer, at launch or later: each opens as a tab, on the graph
  // that is open, or that the app is about to open again.
  Application.on("openFiles", ({ paths }) => {
    showWindow();
    afterStartup(() => {
      for (const path of paths) if (path.toLowerCase().endsWith(".page")) openPage(path);
    });
  });
  // The Dock icon, or a second launch: the window may have been closed with the app left running (macOS).
  Application.on("reopen", showWindow);
  // Quitting puts a downloaded release in place, and takes this window off the list `khonsu` looks in.
  Application.on("quit", () => {
    try {
      callSync("shell.quit");
    } catch (error) {
      console.warn("the shell did not stop cleanly:", error);
    }
  });
  // The last run crashed: say so once, with the report it left.
  const crash = boot.crash;
  if (crash) {
    setTimeout(() => {
      toast(trf("crash.notice", crash.summary), {
        kind: "error",
        title: tr("crash.title"),
        action: { label: tr("crash.show_report"), onPress: () => void revealPath(crash.path) },
      });
    }, 0);
  }
}
