/**
 * KhonsuGraph: a local-first workbench for HawDB graphs.
 *
 * The window is the title bar, the sidebar beside the workspace, and the status bar. State lives in
 * `src/store/`, the Rust it calls in `ext/khonsugraph-native` (reached through `src/native.ts`), and each
 * area of the window in a directory of its own under `src/`.
 */
import { locale, mount, View } from "nsh";
import { ResizablePanel, ResizablePanelGroup } from "nsh/base";
import { Window } from "nsh/desktop";
import { setNativeBackend, type NativeBackend } from "nsh-graph";
import * as graphNative from "nsh-graph/native";
import { initLanguage } from "./src/i18n";
import { MarketplaceHost } from "./src/marketplace";
import { Home, ShellHost, startShell, startupDone, StatusBar, TitleBar, windowOpen } from "./src/shell";
import { Sidebar } from "./src/sidebar";
import { offerRebuild, SourcesHost } from "./src/sources";
import { graph, hooks, loadSettings, openGraph, showingHome, sidebarCollapsed } from "./src/store/app";
import { Toasts } from "./src/ui";
import { Workspace } from "./src/workspace";

// The canvas's force layout and drawing run in Rust (`nsh-graph/native`). Set before any graph view mounts.
setNativeBackend(graphNative as unknown as NativeBackend);

hooks.offerRebuild = offerRebuild;

/** Once for the app's life, outside the window: closing and reopening that starts nothing over. */
function start() {
  startShell();
  void loadSettings()
    .then(async (stored) => {
      initLanguage(stored.values.language, locale());
      // Back to the graph that was open when the app last closed.
      if (stored.lastOpened) await openGraph(stored.lastOpened);
    })
    .catch((error) => console.warn("the last run's state was not restored:", error))
    .finally(startupDone);
}

function App() {
  // With no graph the sidebar has nothing to list, and the home page should have the attention.
  const collapsed = () => sidebarCollapsed() || graph() === null;

  return (
    <View class="flex-1 bg-background">
      <TitleBar />
      <View class="min-h-0 flex-1">
        <ResizablePanelGroup axis="horizontal" class="flex-1" handleClass="w-px bg-border">
          <ResizablePanel size={240} minSize={200} maxSize={460} visible={!collapsed()}>
            <Sidebar />
          </ResizablePanel>
          <ResizablePanel>
            {/* The tabs stay mounted behind the home page: their editors, results and canvases keep their state. */}
            <View class={`flex-1 ${showingHome() ? "hidden" : ""}`}>
              <Workspace />
            </View>
            <If when={showingHome()}>
              <Home />
            </If>
          </ResizablePanel>
        </ResizablePanelGroup>
      </View>
      <StatusBar />
      <ShellHost />
      <SourcesHost />
      <MarketplaceHost />
      <Toasts />
    </View>
  );
}

mount(() => {
  start();
  return (
    <Window id="main" titleBar={{ style: "hidden" }} open={windowOpen()} onOpenChange={({ open }) => windowOpen.set(open)}>
      {App}
    </Window>
  );
});
