/**
 * Choosing a graph: explains that a graph is a folder, checks a choice before trying it, and keeps the
 * dialog open with what went wrong and what to do next. The checks are Rust's (`khonsu_core::location`,
 * through `shell.checkFolder`, `shell.newGraphPath` and `shell.suggestLocation`).
 */
import { signal, Text, View } from "nsh";
import { CircleCheck, FolderOpen } from "nsh-icon-lucide";
import { tr, trf } from "../i18n";
import { call, NativeError, pickPath } from "../native";
import { openCsvSource } from "../sources";
import { graph, graphDialog, hooks, openErrorMessage, openGraph, readOnly, recent } from "../store/app";
import { Button, Dialog, Icon, Spinner, TextField } from "../ui";
import { design } from "./scale";

const DIALOG_WIDTH = 560;

type Purpose = "open" | "new" | "import";

/** What a path chosen as a graph turned out to be (`shell.checkFolder`). */
export interface FolderCheck {
  kind: "graph" | "missing" | "csv" | "file" | "inside" | "holds" | "not_a_graph";
  /** The path, without the quotes and spaces it was pasted with. */
  path: string;
  name: string;
  /** The graph it is inside. */
  graph?: string;
  /** The names of the graphs it holds. */
  graphs?: string[];
}

/** Where a new graph would go, or why it cannot (`shell.newGraphPath`). */
export type Target = { path: string; problem?: undefined } | { problem: "no_name" | "bad_name" | "no_location" | "location_missing" | "taken"; path?: string };

/** What a choice is, for a person. `null` when there is nothing to warn about. */
export function checkMessage(check: FolderCheck): string | null {
  switch (check.kind) {
    case "graph":
      return null;
    case "missing":
      return tr("graph_dialog.check.missing");
    case "csv":
      return tr("graph_dialog.check.csv");
    case "file":
      return tr("graph_dialog.check.file");
    case "inside":
      return trf("graph_dialog.check.inside", check.graph ?? "");
    case "holds":
      return trf("graph_dialog.check.holds", (check.graphs ?? []).join(", "));
    case "not_a_graph":
      return tr("graph_dialog.check.not_a_graph");
  }
}

export function problemMessage(target: Target): string {
  switch (target.problem) {
    case "no_name":
      return tr("graph_dialog.new.no_name");
    case "bad_name":
      return tr("graph_dialog.new.bad_name");
    case "no_location":
      return tr("graph_dialog.new.no_location");
    case "location_missing":
      return tr("graph_dialog.new.location_missing");
    case "taken":
      return trf("graph_dialog.new.taken", target.path ?? "");
    default:
      return "";
  }
}

const TITLE: Record<Purpose, string> = { open: "title_bar.open_graph", new: "title_bar.new_graph", import: "home.import_csv" };
const SUBMIT: Record<Purpose, string> = { open: "graph_dialog.open.submit", new: "graph_dialog.new.submit", import: "graph_dialog.import.submit" };

/** The form of one showing of the dialog: made as it opens, gone as it closes. */
function GraphForm(props: { purpose: Purpose }) {
  const purpose = props.purpose;
  const creating = purpose !== "open";
  /** The graph to open, or the folder to put a new one in. */
  const path = signal("");
  const name = signal("");
  const check = signal<FolderCheck | null>(null);
  const target = signal<Target>({ problem: "no_name" });
  /** Looking for a place a graph can really be made. */
  const probing = signal(creating);
  /** Nowhere usable was found, so the person has to choose. */
  const noSuggestion = signal(false);
  const busy = signal(false);
  const error = signal<string | null>(null);

  // Each keystroke asks Rust again; an answer that a later one overtook is dropped.
  let asked = 0;
  function recheck() {
    const mine = ++asked;
    if (creating) {
      call<Target>("shell.newGraphPath", { location: path(), name: name() }).then(
        (found) => mine === asked && target.set(found),
        () => {},
      );
    } else if (path().trim() === "") {
      check.set(null);
    } else {
      call<FolderCheck>("shell.checkFolder", { text: path() }).then(
        (found) => mine === asked && check.set(found),
        () => {},
      );
    }
  }

  function edited(field: typeof path, value: string) {
    if (value === field()) return;
    field.set(value);
    error.set(null);
    recheck();
  }

  // Off the UI thread, since it makes and removes a real graph.
  if (creating) {
    call<string | null>("shell.suggestLocation", { recent: recent() })
      .catch(() => null)
      .then((place) => {
        probing.set(false);
        // Don't overwrite a place chosen while this ran.
        const untouched = path().trim() === "";
        if (place && untouched) edited(path, place);
        else if (!place) noSuggestion.set(untouched);
      });
  }

  async function browse() {
    const picked = await pickPath("folder", tr(creating ? "graph_dialog.new.location" : "graph_dialog.open.submit")).catch(() => null);
    if (!picked) return;
    noSuggestion.set(false);
    edited(path, picked);
  }

  const ready = () => (creating ? target().problem === undefined : check()?.kind === "graph");

  async function submit() {
    // Opening does not wait for the check to be on screen: a path pasted and entered at once is checked here.
    if (busy() || (creating ? !ready() : path().trim() === "")) return;
    busy.set(true);
    error.set(null);
    let where: string;
    try {
      // Asked again rather than trusted: the answer on screen may be a keystroke behind.
      if (creating) {
        const found = await call<Target>("shell.newGraphPath", { location: path(), name: name() });
        if (found.problem !== undefined) {
          error.set(problemMessage(found));
          busy.set(false);
          return;
        }
        where = found.path;
      } else {
        const mine = ++asked;
        const found = await call<FolderCheck>("shell.checkFolder", { text: path() });
        // Typed over meanwhile: that text was not what was entered.
        if (mine === asked) check.set(found);
        if (mine !== asked || found.kind !== "graph") {
          busy.set(false);
          return;
        }
        where = found.path;
      }
    } catch (raw) {
      busy.set(false);
      error.set((raw as NativeError).message);
      return;
    }
    try {
      if (!(await openGraph(where, { create: creating, quiet: true }))) {
        // Another open was running: nothing was tried.
        busy.set(false);
        return;
      }
      graphDialog.set(null);
      if (purpose === "import") openCsvSource();
    } catch (raw) {
      const failure = raw as NativeError;
      if (failure.kind === "old_format" && hooks.offerRebuild) {
        // Written by an older HawDB: there's a dialog for that already.
        graphDialog.set(null);
        hooks.offerRebuild(String(failure.detail.path ?? where));
      } else {
        busy.set(false);
        error.set(openErrorMessage(failure));
      }
    }
  }

  const pathRow = () => (
    <View class="flex-row gap-2">
      <TextField
        class="min-w-0 flex-1"
        size="sm"
        verbatim
        autoFocus={!creating}
        value={path()}
        onChange={(value) => edited(path, value)}
        onSubmit={() => void submit()}
        placeholder={tr(creating ? "graph_dialog.new.location_placeholder" : "graph_dialog.open.placeholder")}
        accessibilityLabel={tr(creating ? "graph_dialog.new.location" : "graph_dialog.open.placeholder")}
        testID="graph-path-input"
      />
      <Button variant="outline" size="md" icon={FolderOpen} label={tr("graph_dialog.browse")} disabled={busy()} onPress={() => void browse()} testID="graph-browse" />
    </View>
  );

  /** Someone who picked data rather than a graph is offered the dialog's sibling. */
  const suggestImport = () => !creating && check() !== null && check()?.kind !== "graph";
  /** CSV into the graph already open, for someone who doesn't want a new one. */
  const importInto = () => (purpose === "import" && !readOnly() ? (graph()?.name ?? null) : null);

  return (
    <View class="gap-4 pb-2" testID={`graph-form-${purpose}`}>
      <If
        when={creating}
        else={
          <View class="gap-3">
            <Text class="text-sm text-muted-foreground">{tr("graph_dialog.open.explain")}</Text>
            {pathRow()}
            {/* Not after a try that failed: the error below says otherwise. */}
            <If when={check()?.kind === "graph" && error() === null}>
              <View class="flex-row items-center gap-1" testID="graph-check-ok">
                <Icon name={CircleCheck} size={12} tone="success" />
                <Text class="text-sm text-success">{trf("graph_dialog.check.graph", check()?.name ?? "")}</Text>
              </View>
            </If>
            <If when={((found) => (found ? checkMessage(found) : null))(check())}>
              {(message) => (
                <Text class="text-sm text-warning" testID="graph-check-warning">
                  {message()}
                </Text>
              )}
            </If>
          </View>
        }
      >
        <View class="gap-3">
          <Text class="text-sm text-muted-foreground">{tr(purpose === "import" ? "graph_dialog.import.explain" : "graph_dialog.new.explain")}</Text>
          <View class="gap-1">
            <Text class="text-sm text-foreground">{tr("graph_dialog.new.name")}</Text>
            <TextField
              size="sm"
              verbatim
              autoFocus
              value={name()}
              onChange={(value) => edited(name, value)}
              onSubmit={() => void submit()}
              placeholder={tr("graph_dialog.new.name_placeholder")}
              accessibilityLabel={tr("graph_dialog.new.name")}
              testID="graph-name-input"
            />
          </View>
          <View class="gap-1">
            <Text class="text-sm text-foreground">{tr("graph_dialog.new.location")}</Text>
            {pathRow()}
          </View>
          <If when={probing()}>
            <View class="flex-row items-center gap-2">
              <Spinner size={12} />
              <Text class="text-sm text-muted-foreground">{tr("graph_dialog.new.probing")}</Text>
            </View>
          </If>
          <If when={noSuggestion()}>
            <Text class="text-sm text-warning">{tr("graph_dialog.new.no_suggestion")}</Text>
          </If>
          <If
            when={target().problem === undefined}
            else={
              // Empty fields are just not filled in yet.
              <If when={target().problem !== "no_name" && target().problem !== "no_location"}>
                <Text class="text-sm text-warning" testID="graph-new-problem">
                  {problemMessage(target())}
                </Text>
              </If>
            }
          >
            <Text class="text-xs text-muted-foreground" testID="graph-will-create">
              {trf("graph_dialog.new.will_create", target().path ?? "")}
            </Text>
          </If>
        </View>
      </If>
      <If when={error()}>
        {(message) => (
          <View class="rounded-md border border-destructive p-2" testID="graph-error">
            <Text class="text-sm text-foreground select-text">{message()}</Text>
          </View>
        )}
      </If>
      <View class="flex-row items-center gap-2">
        <If when={suggestImport()}>
          <Button variant="outline" label={tr("home.import_csv")} onPress={() => graphDialog.set("import")} testID="graph-import-instead" />
        </If>
        <If when={importInto()}>
          {(open) => (
            <Button
              variant="outline"
              label={trf("graph_dialog.import.into_open", open())}
              onPress={() => {
                graphDialog.set(null);
                openCsvSource();
              }}
              testID="graph-import-open"
            />
          )}
        </If>
        <View class="flex-1" />
        <Button variant="outline" label={tr("common.cancel")} onPress={() => graphDialog.set(null)} testID="graph-cancel" />
        <Button variant="primary" label={tr(SUBMIT[purpose])} disabled={!ready() || busy()} onPress={() => void submit()} testID="graph-submit" />
      </View>
    </View>
  );
}

/** The Open graph / New graph / Import CSV dialog, shown while `graphDialog` names one. */
export function GraphDialog() {
  return (
    <Dialog open={graphDialog() !== null} onClose={() => graphDialog.set(null)} title={tr(TITLE[graphDialog() ?? "open"])} width={design(DIALOG_WIDTH)} testID="graph-dialog">
      {/* Keyed by its purpose, so switching to Import starts a form of its own. */}
      <Each of={graphDialog() ? [graphDialog() as Purpose] : []} key={(purpose) => purpose}>
        {(purpose) => <GraphForm purpose={purpose()} />}
      </Each>
    </Dialog>
  );
}
