/**
 * A source's configuration form: a name and the fields its plugin describes, with Test, Preview and Import.
 * Import saves the source (secrets to the keychain) and runs a full sync.
 */
import { cleanup, Scroll, signal, Text, View, type Signal } from "nsh";
import { Checkbox, Input } from "nsh/base";
import { Check, Folder } from "nsh-icon-lucide";
import { tr, trf } from "../i18n";
import { call, pickPath, toJson, type NativeError } from "../native";
import { reloadLists, syncing, toastError } from "../store/app";
import type { Json, Source } from "../types";
import { Button, Dialog, Icon, IconButton, Spinner, TextField } from "../ui";
import { cancelSync, closeDialog, graphChanged, PICKS_EITHER, progressLine, sayReport, type SourcesDialog } from "./flow";
import { failureText, permissionLines, type ConfigField, type Preview, type SyncReport } from "./model";

type FormDialog = Extract<SourcesDialog, { kind: "form" }>;

/** What a field starts with: the source's value, else the plugin's default, as text to edit. */
function initialText(field: ConfigField, current: Json | undefined): string {
  if (typeof current === "string") return current;
  if (current === null || current === undefined) return "";
  return field.kind === "json" ? toJson(current, 2) : toJson(current);
}

/** A JSON field that is not a secret is edited on several lines; every other text on one. */
const multiline = (field: ConfigField) => field.kind === "json" && !field.secret;

export function SourceForm(props: { form: FormDialog }) {
  // One form per opening of the dialog: what it is for does not change under it.
  const { plugin, describe, directoryFields, existing } = props.form;
  const fields = describe.config ?? [];

  const name = signal(existing?.name ?? plugin.name);
  const texts = new Map<string, Signal<string>>();
  const flags = new Map<string, Signal<boolean>>();
  for (const field of fields) {
    const current = (existing?.config[field.key] as Json | undefined) ?? field.default;
    if (field.kind === "bool") flags.set(field.key, signal(current === true));
    else texts.set(field.key, signal(initialText(field, current)));
  }

  const busy = signal<"test" | "preview" | "sync" | null>(null);
  const message = signal<{ ok: boolean; text: string } | null>(null);
  const preview = signal<Preview | null>(null);

  // A sync goes on after the dialog is closed; what it comes to is then said in a toast.
  let open = true;
  cleanup(() => {
    open = false;
  });

  const storedSecret = (field: ConfigField) => !!field.secret && !!existing?.secret_keys.includes(field.key);

  /** The form as Rust checks and sends it. */
  const filled = () => {
    const values: Record<string, string | boolean> = {};
    for (const [key, text] of texts) values[key] = text();
    for (const [key, flag] of flags) values[key] = flag();
    return { plugin: plugin.id, fields, values, existing: existing?.id ?? null };
  };

  const start = (what: "test" | "preview" | "sync") => {
    busy.set(what);
    message.set(null);
    progressLine.set(null);
  };

  const fail = (error: unknown) => message.set({ ok: false, text: failureText(error as NativeError) });

  const test = async () => {
    if (busy()) return;
    start("test");
    try {
      const result = await call<{ ok: boolean; message: string }>("sources.test", filled());
      message.set({ ok: result.ok, text: result.message });
    } catch (error) {
      fail(error);
    }
    busy.set(null);
  };

  const runPreview = async () => {
    if (busy()) return;
    start("preview");
    try {
      preview.set(await call<Preview>("sources.preview", filled()));
    } catch (error) {
      fail(error);
    }
    busy.set(null);
  };

  /** Save the source (secrets to the keychain), then run a full sync. */
  const runImport = async () => {
    if (busy()) return;
    // Before the save, not after: a second press while it runs would save the source twice.
    start("sync");
    let source: Source;
    try {
      source = await call<Source>("sources.save", { ...filled(), name: name(), pluginName: describe.name });
    } catch (error) {
      fail(error);
      busy.set(null);
      return;
    }
    void reloadLists();
    syncing.set(source.name);
    let report: SyncReport | null = null;
    let failure = "";
    try {
      report = await call<SyncReport>("sources.sync", { id: source.id, mode: "full" });
    } catch (error) {
      failure = failureText(error as NativeError);
    }
    busy.set(null);
    syncing.set(null);
    void reloadLists();
    if (report) {
      if (open) closeDialog();
      sayReport(report);
      graphChanged();
    } else if (open) {
      message.set({ ok: false, text: failure });
    } else {
      toastError(failure, tr("sources.failed"));
    }
  };

  const browse = async (field: ConfigField, kind: "file" | "folder" | "any") => {
    try {
      const path = await pickPath(kind);
      if (path) texts.get(field.key)?.set(path);
    } catch (error) {
      fail(error);
    }
  };

  const title = existing ? trf("sources.edit_title", existing.name) : trf("sources.add_title", describe.name);
  const chips = () => {
    const p = preview();
    if (!p) return [];
    return [...Object.entries(p.labels).map(([label, n]) => `${label} · ${n}`), ...Object.entries(p.relationship_types).map(([type, n]) => `→${type} · ${n}`)];
  };

  return (
    <Dialog
      open
      onClose={closeDialog}
      title={title}
      width={640}
      testID="source-form"
      footer={
        <>
          <Button variant="ghost" label={tr("sources.stop")} onPress={cancelSync} testID="source-stop" />
          <View class="flex-1" />
          <Button variant="outline" label={tr("common.close")} onPress={closeDialog} testID="source-close" />
          <Button variant="outline" label={tr("sources.test")} onPress={() => void test()} testID="source-test" />
          <Button variant="outline" label={tr("sources.preview")} onPress={() => void runPreview()} testID="source-preview" />
          <Button variant="primary" label={tr("sources.import")} onPress={() => void runImport()} testID="source-import" />
        </>
      }
    >
      <Scroll class="shrink" style={{ maxHeight: 560 }}>
        <View class="gap-3 pb-1 pr-2">
          <If when={describe.description}>
            <Text class="text-sm text-muted-foreground">{describe.description}</Text>
          </If>
          <View class="gap-1">
            <Text class="text-xs text-muted-foreground">{tr("sources.name")}</Text>
            <TextField size="sm" value={name()} onChange={name.set} testID="source-name" accessibilityLabel={tr("sources.name")} />
          </View>
          <Each of={fields} key={(field) => field.key}>
            {(item) => {
              const field = item();
              const label = `${field.label}${field.required ? " *" : ""}`;
              const text = texts.get(field.key);
              const flag = flags.get(field.key);
              const dirHint = directoryFields.includes(field.key);
              const help = field.help ?? "";
              return (
                <View class="gap-1">
                  <Text class="text-xs text-muted-foreground">{label}</Text>
                  <If when={flag}>
                    {(on) => (
                      <Checkbox
                        checked={on()()}
                        onChange={(e) => on().set(e.checked)}
                        accessibilityLabel={field.label}
                        testID={`source-field-${field.key}`}
                        class="self-start"
                        indicatorClass="size-4 items-center justify-center rounded border border-input bg-background checked:border-primary checked:bg-primary"
                        indicator={
                          <If when={on()()}>
                            <Icon name={Check} size={12} tone="primary-foreground" />
                          </If>
                        }
                      />
                    )}
                  </If>
                  <If when={text && multiline(field) ? text : undefined}>
                    {(value) => (
                      <Input
                        multiline
                        value={value()()}
                        onChange={(e) => value().set(e.value)}
                        placeholder={help}
                        autoCapitalize="none"
                        autoCorrect={false}
                        accessibilityLabel={field.label}
                        testID={`source-field-${field.key}`}
                        class="rounded-(--radius) border border-input bg-background px-3 py-2 font-mono text-xs text-foreground placeholder:text-muted-foreground focus:border-ring"
                        style={{ minHeight: 84, textAlignVertical: "top" }}
                      />
                    )}
                  </If>
                  <If when={text && !multiline(field) ? text : undefined}>
                    {(value) => (
                      <View class="flex-row items-center gap-1">
                        <TextField
                          class="flex-1"
                          size="sm"
                          verbatim
                          masked={!!field.secret}
                          value={value()()}
                          onChange={value().set}
                          placeholder={storedSecret(field) ? tr("sources.secret_stored") : help}
                          accessibilityLabel={field.label}
                          testID={`source-field-${field.key}`}
                        />
                        <If when={field.kind === "file"}>
                          {/* Where one prompt cannot offer both, the field's wording says which it wants, and a folder can still be asked for. */}
                          <Button
                            size="sm"
                            variant="outline"
                            label={tr("sources.browse")}
                            onPress={() => void browse(field, PICKS_EITHER ? "any" : dirHint ? "folder" : "file")}
                            testID={`source-browse-${field.key}`}
                          />
                          <If when={!PICKS_EITHER && !dirHint}>
                            <IconButton
                              size="sm"
                              variant="outline"
                              icon={Folder}
                              label={tr("sources.browse_folder")}
                              onPress={() => void browse(field, "folder")}
                              testID={`source-browse-folder-${field.key}`}
                            />
                          </If>
                        </If>
                      </View>
                    )}
                  </If>
                  <If when={help !== "" && (flag !== undefined || field.kind === "json")}>
                    <Text class="text-xs text-muted-foreground">{help}</Text>
                  </If>
                </View>
              );
            }}
          </Each>
          <Text class="text-xs text-muted-foreground">{`${tr("permissions.declared")}: ${permissionLines(plugin.permissions).join("; ")}`}</Text>
          <If when={busy()}>
            {(what) => (
              <View class="flex-row items-center gap-2" testID="source-busy">
                <Spinner />
                <Text class="text-sm text-foreground">{tr(what() === "test" ? "sources.testing" : what() === "preview" ? "sources.previewing" : "sources.syncing")}</Text>
                <If when={progressLine()}>{(line) => <Text class="shrink text-xs text-muted-foreground line-clamp-1">{line()}</Text>}</If>
              </View>
            )}
          </If>
          <If when={message()}>
            {(m) => (
              <View class={`rounded-md p-2 ${m().ok ? "bg-success/10" : "bg-destructive/10"}`} testID={m().ok ? "source-message-ok" : "source-message-error"}>
                <Text class={`font-mono text-sm select-text ${m().ok ? "text-success" : "text-destructive"}`}>{m().text}</Text>
              </View>
            )}
          </If>
          <If when={preview()}>
            {(p) => (
              <View class="gap-1 rounded-md border border-border p-2" testID="source-preview-box">
                <Text class="text-sm font-semibold text-foreground">{trf("sources.preview_title", p().nodes, p().edges)}</Text>
                <View class="flex-row flex-wrap gap-1">
                  <Each of={chips()} key={(chip) => chip}>
                    {(chip) => (
                      <View class="rounded-sm bg-secondary px-1.5">
                        <Text class="text-xs text-secondary-foreground">{chip()}</Text>
                      </View>
                    )}
                  </Each>
                </View>
                <Text class="text-xs text-muted-foreground">{tr("sources.samples")}</Text>
                <Each of={p().samples}>{(sample) => <Text class="font-mono text-xs text-foreground line-clamp-1">{sample()}</Text>}</Each>
              </View>
            )}
          </If>
        </View>
      </Scroll>
    </Dialog>
  );
}
