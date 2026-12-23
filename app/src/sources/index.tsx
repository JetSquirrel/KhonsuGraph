/**
 * Data sources: adding one (a plugin and its configuration), syncing it into the open graph, and
 * rebuilding a graph from its sources. Dialogs and progress are drawn by `<SourcesHost />`, which the
 * window mounts once.
 */
import { cleanup, Image, Text, View, type JSX } from "nsh";
import { Button as BaseButton } from "nsh/base";
import { Menu } from "nsh/desktop";
import { Plus } from "nsh-icon-lucide";
import logo from "../../assets/logo.png";
import { tr, trf } from "../i18n";
import { openMarketplace } from "../marketplace";
import { onNative } from "../native";
import { Button, Dialog } from "../ui";
import {
  approve,
  beginConfigure,
  closeDialog,
  confirmRemove,
  dialog,
  installPlugin,
  noteProgress,
  openAddSource,
  PICKS_EITHER,
  remoteSyncEnded,
  remoteSyncStarted,
  runRebuild,
  type SourcesDialog,
} from "./flow";
import { SourceForm } from "./Form";
import { permissionLines, type PluginChoice } from "./model";

export {
  beginConfigure,
  cancelSync,
  configurePlugin,
  fullSyncSource,
  installPlugin,
  offerRebuild,
  openAddSource,
  openCsvSource,
  openEditSource,
  removeSource,
  syncSource,
} from "./flow";
export { permissionLines, timeAgo } from "./model";

/** The prompt an empty graph shows where results would be. */
export function EmptyGraphPrompt(): JSX.Element {
  return (
    <View class="flex-1 items-center justify-center gap-3" testID="empty-graph">
      <Image src={logo} class="size-16 rounded-lg" />
      <Text class="text-lg font-semibold text-foreground">{tr("empty_graph.title")}</Text>
      <Text class="text-center text-sm text-muted-foreground" style={{ maxWidth: 420 }}>
        {tr("empty_graph.body")}
      </Text>
      <Button variant="primary" icon={Plus} label={tr("sources.add")} onPress={openAddSource} testID="empty-add-source" />
    </View>
  );
}

/**
 * Asks where a plugin to install is. One prompt takes a folder or a `.zip` where the system's dialog can;
 * elsewhere a menu asks which first.
 */
export function chooseInstall(): void {
  if (PICKS_EITHER) {
    void installPlugin();
    return;
  }
  void Menu.popup([
    { label: tr("sources.install_folder"), onSelect: () => void installPlugin("folder") },
    { label: tr("sources.install_zip"), onSelect: () => void installPlugin("file") },
  ]);
}

function of<K extends SourcesDialog["kind"]>(kind: K): Extract<SourcesDialog, { kind: K }> | undefined {
  const now = dialog();
  return now?.kind === kind ? (now as Extract<SourcesDialog, { kind: K }>) : undefined;
}

function PluginCard(props: { plugin: PluginChoice }) {
  // A plugin that could not describe itself cannot be configured; one waiting for approval can be chosen,
  // and is asked about first.
  const disabled = () => props.plugin.error !== undefined;
  const waiting = () => props.plugin.describe === undefined && props.plugin.error === undefined;
  return (
    <BaseButton
      disabled={disabled()}
      onPress={() => {
        closeDialog();
        beginConfigure(props.plugin, null);
      }}
      testID={`plugin-card-${props.plugin.id}`}
      accessibilityLabel={props.plugin.name}
      class="gap-1 rounded-lg border border-border p-3 hover:border-primary focus-visible:ring-2 ring-ring disabled:hover:border-border"
      style={{ width: 190 }}
    >
      <View class="flex-row items-center gap-2">
        <Text class="shrink text-sm font-semibold text-foreground">{props.plugin.name}</Text>
        <If when={props.plugin.builtin}>
          <View class="rounded-sm bg-secondary px-1">
            <Text class="text-xs text-secondary-foreground">{tr("plugins.builtin")}</Text>
          </View>
        </If>
      </View>
      <Text class="text-xs text-muted-foreground">{props.plugin.describe?.description ?? props.plugin.error ?? props.plugin.description}</Text>
      <If when={waiting()}>
        <Text class="text-xs text-warning">{tr("plugins.needs_approval")}</Text>
      </If>
    </BaseButton>
  );
}

/** The sources' dialogs and sync progress; mounted once by the window. */
export function SourcesHost(): JSX.Element {
  const stop = [
    onNative("sources.progress", (payload) => noteProgress(payload?.event ?? payload)),
    onNative("sources.syncStarted", remoteSyncStarted),
    onNative("sources.syncEnded", remoteSyncEnded),
  ];
  cleanup(() => stop.forEach((off) => off()));

  return (
    <>
      <If when={of("choose")}>
        {(d) => (
          <Dialog
            open
            onClose={closeDialog}
            title={tr("sources.choose_plugin")}
            width={640}
            testID="choose-plugin"
            footer={
              <>
                <Button
                  variant="outline"
                  icon={Plus}
                  label={tr("marketplace.more")}
                  testID="choose-marketplace"
                  onPress={() => {
                    closeDialog();
                    openMarketplace();
                  }}
                />
                <Button
                  variant="outline"
                  label={tr("plugins.install")}
                  testID="choose-install"
                  onPress={() => {
                    closeDialog();
                    chooseInstall();
                  }}
                />
                <View class="flex-1" />
                <Button variant="outline" label={tr("common.cancel")} onPress={closeDialog} testID="choose-cancel" />
              </>
            }
          >
            <View class="flex-row flex-wrap gap-2">
              <If when={d().plugins.length === 0}>
                <Text class="text-sm text-muted-foreground">{tr("sources.plugins_empty")}</Text>
              </If>
              <Each of={d().plugins} key={(plugin) => plugin.id}>
                {(plugin) => <PluginCard plugin={plugin()} />}
              </Each>
            </View>
          </Dialog>
        )}
      </If>

      <If when={of("permissions")}>
        {(d) => (
          <Dialog
            open
            onClose={closeDialog}
            title={tr("permissions.title")}
            width={480}
            testID="plugin-permissions"
            footer={
              <>
                <Button variant="outline" label={tr("common.cancel")} onPress={closeDialog} testID="permissions-cancel" />
                <Button variant="primary" label={tr("permissions.approve")} onPress={() => approve(d().plugin, d().existing)} testID="permissions-approve" />
              </>
            }
          >
            <View class="gap-2">
              <Text class="text-sm font-semibold text-foreground">{`${d().plugin.name} ${d().plugin.version}`}</Text>
              <If when={d().plugin.approval === "changed"}>
                <Text class="text-sm text-warning">{tr("permissions.changed")}</Text>
              </If>
              <Text class="text-sm text-muted-foreground">{tr("permissions.body")}</Text>
              <Each of={permissionLines(d().plugin.permissions)}>{(line) => <Text class="text-sm text-foreground">{`• ${line()}`}</Text>}</Each>
              <Text class="font-mono text-xs text-muted-foreground select-text">{d().plugin.dir}</Text>
            </View>
          </Dialog>
        )}
      </If>

      <If when={of("form")}>{(d) => <SourceForm form={d()} />}</If>

      <If when={of("remove")}>
        {(d) => (
          <Dialog
            open
            onClose={closeDialog}
            title={trf("sources.remove_title", d().source.name)}
            width={440}
            testID="remove-source"
            footer={
              <>
                <Button variant="outline" label={tr("common.cancel")} onPress={closeDialog} testID="remove-cancel" />
                <Button variant="danger" label={tr("sources.remove")} onPress={() => void confirmRemove(d().source)} testID="remove-confirm" />
              </>
            }
          >
            <Text class="text-sm text-muted-foreground">{tr("sources.remove_body")}</Text>
          </Dialog>
        )}
      </If>

      <If when={of("rebuild")}>
        {(d) => {
          const canRebuild = () => d().sources.length > 0 && d().missing.length === 0;
          const body = () =>
            d().sources.length === 0
              ? trf("rebuild.no_sources", d().path)
              : d().missing.length > 0
                ? trf("rebuild.missing_plugins", d().path, d().missing.join(", "))
                : trf("rebuild.body", d().path, d().sources.join(", "));
          return (
            <Dialog
              open
              onClose={closeDialog}
              title={tr("rebuild.title")}
              width={480}
              testID="rebuild-graph"
              footer={
                <>
                  <Button variant="outline" label={tr("common.cancel")} onPress={closeDialog} testID="rebuild-cancel" />
                  <If when={canRebuild()}>
                    <Button variant="primary" label={tr("rebuild.action")} onPress={() => void runRebuild(d().path)} testID="rebuild-confirm" />
                  </If>
                </>
              }
            >
              <Text class="text-sm text-muted-foreground">{body()}</Text>
            </Dialog>
          );
        }}
      </If>
    </>
  );
}
