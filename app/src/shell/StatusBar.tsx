/** Bottom status bar: the open graph on the left, the last query and the versions on the right. */
import { openUrl, Text, View, type JSX } from "nsh";
import { Button as BaseButton } from "nsh/base";
import { CircleCheck, CircleX } from "nsh-icon-lucide";
import { formatDuration, tr, trf } from "../i18n";
import { graph, lastQuery, opening, schema, syncing } from "../store/app";
import { Icon, Separator, Spinner, Tooltip } from "../ui";
import { boot } from "./boot";
import { design } from "./scale";
import { checkForUpdates, restartToUpdate, updateStatus } from "./update";

function Busy(props: { text: string; testID?: string }) {
  return (
    <View class="flex-row items-center gap-1.5" testID={props.testID}>
      <Spinner size={12} />
      <Text class="text-xs text-foreground">{props.text}</Text>
    </View>
  );
}

function Left(): JSX.Element {
  /** What is going on, when something is: it takes the graph's place. */
  const busy = () => (opening() ? tr("status_bar.opening") : syncing() ? trf("status_bar.syncing", syncing() ?? "") : null);
  return (
    <If
      when={busy()}
      else={
        <If
          when={graph()}
          else={
            <View class="flex-row items-center gap-1.5" testID="status-no-graph">
              <Icon name={CircleX} size={12} tone="muted-foreground" />
              <Text class="text-xs text-foreground">{tr("status_bar.no_graph")}</Text>
            </View>
          }
        >
          {(info) => (
            <View class="min-w-0 shrink flex-row items-center gap-1.5" testID="status-graph">
              <Icon name={CircleCheck} size={12} tone="success" />
              <Text class="font-mono text-xs text-foreground line-clamp-1">{info().path}</Text>
              <If when={schema()}>
                {(s) => (
                  <Text class="text-xs text-muted-foreground" testID="status-counts">
                    {trf("status_bar.counts", s().node_count, s().relationship_count)}
                  </Text>
                )}
              </If>
            </View>
          )}
        </If>
      }
    >
      {(text) => <Busy text={text()} testID="status-busy" />}
    </If>
  );
}

function lastQueryText(): string | null {
  const stats = lastQuery();
  if (!stats) return null;
  let text = trf("status_bar.last_query", formatDuration(stats.elapsedMs), stats.rows);
  if (stats.nodes + stats.edges > 0) text += trf("status_bar.last_query_graph", stats.nodes, stats.edges);
  return text;
}

/** A line of the bar that does something when pressed, with what it does as its tooltip. */
function Link(props: { text: string; hint: string; onPress: () => void; strong?: boolean; testID: string }) {
  return (
    <BaseButton onPress={props.onPress} testID={props.testID} accessibilityLabel={props.text} tooltip={<Tooltip text={props.hint} />} class="group">
      <Text class={props.strong ? "text-xs font-medium text-primary" : "text-xs text-muted-foreground group-hover:text-foreground"}>{props.text}</Text>
    </BaseButton>
  );
}

/**
 * KhonsuGraph's version, which checks for a newer one when pressed, and, once one is found, the way to it
 * instead.
 */
function UpdateStatus(): JSX.Element {
  const version = `KhonsuGraph ${boot.version} · HawDB ${boot.hawdb}`;
  /** A check or a download under way, in words. */
  const busy = () => {
    const status = updateStatus();
    return status.state === "checking" ? tr("status_bar.update.checking") : status.state === "downloading" ? trf("status_bar.update.downloading", status.tag) : null;
  };
  /** What a press does now, and how the bar says it. */
  const link = () => {
    const status = updateStatus();
    switch (status.state) {
      case "ready":
        return { id: "update-ready", strong: true, text: trf("status_bar.update.restart", status.tag), hint: tr("status_bar.update.restart_hint"), onPress: restartToUpdate };
      case "available":
        return { id: "update-available", strong: true, text: trf("status_bar.update.available", status.tag), hint: status.url, onPress: () => void openUrl(status.url) };
      case "upToDate":
        return { id: "update-check", strong: false, text: `${version} · ${tr("status_bar.update.latest")}`, hint: tr("status_bar.update.check"), onPress: checkForUpdates };
      case "failed":
        return { id: "update-check", strong: false, text: `${version} · ${tr("status_bar.update.failed")}`, hint: status.error, onPress: checkForUpdates };
      default:
        return { id: "update-check", strong: false, text: version, hint: tr("status_bar.update.check"), onPress: checkForUpdates };
    }
  };
  return (
    <If when={busy()} else={<Link testID={link().id} strong={link().strong} text={link().text} hint={link().hint} onPress={() => link().onPress()} />}>
      {(text) => <Busy text={text()} testID="update-busy" />}
    </If>
  );
}

export function StatusBar() {
  return (
    <View class="flex-row items-center gap-3 border-t border-border bg-background px-3" style={{ height: design(32) }} testID="status-bar">
      <Left />
      <View class="flex-1" />
      <If when={lastQueryText()}>
        {(text) => (
          <View class="flex-row items-center gap-3 self-stretch">
            <Separator vertical class="my-2" />
            <Text class="font-mono text-xs text-foreground" testID="status-last-query">
              {text()}
            </Text>
          </View>
        )}
      </If>
      <Separator vertical class="my-2" />
      <UpdateStatus />
    </View>
  );
}
