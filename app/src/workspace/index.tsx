/**
 * The center of the window: the tab bar, the active tab's toolbar and editor, and its results. Every tab
 * stays drawn, the ones behind hidden, so editors, grids and canvases keep what they hold.
 */
import { View, type JSX } from "nsh";
import "./strings";
import { PageToolbar, PageView } from "../page";
import { active, activeTab, tabs, type WorkspaceTab } from "../store/workspace";
import { QueryPane, QueryToolbar } from "./QueryPane";
import { TabBar } from "./TabBar";

export function Workspace(): JSX.Element {
  return (
    <View class="min-w-0 flex-1 bg-background" testID="workspace">
      <TabBar />
      <If when={activeTab()?.kind === "query"}>
        <QueryToolbar />
      </If>
      <Each of={tabs()} key={(tab) => tab.id}>
        {(tab, index) => <TabPane tab={tab()} active={index() === active()} />}
      </Each>
    </View>
  );
}

function TabPane(props: { tab: WorkspaceTab; active: boolean }) {
  // A tab is a query or a page for as long as it is open.
  const tab = props.tab;
  return (
    <View class={`min-h-0 flex-1 ${props.active ? "" : "hidden"}`}>
      {tab.kind === "query" ? (
        <QueryPane tab={tab} active={props.active} />
      ) : (
        <>
          <PageToolbar path={tab.path} />
          <View class="min-h-0 flex-1">
            <PageView path={tab.path} active={props.active} />
          </View>
        </>
      )}
    </View>
  );
}
