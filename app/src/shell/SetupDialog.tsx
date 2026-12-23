/**
 * The "Command line & AI" dialog: put `khonsu` on the PATH, and hand AI agents what they need to use it.
 * The work is Rust's (`shell/setup.rs`).
 */
import { Clipboard, signal, Text, View, type JSX } from "nsh";
import { CircleCheck, Copy } from "nsh-icon-lucide";
import { tr, trf } from "../i18n";
import { call, NativeError } from "../native";
import { toast, toastError } from "../store/app";
import { Button, Dialog, Icon, IconButton, Separator } from "../ui";
import { design } from "./scale";
import "./strings";

const DIALOG_WIDTH = 520;

/** Where the command and the skill stand on this machine (`shell.setupStatus`). */
export interface SetupStatus {
  command: { state: "installed" | "elsewhere" | "not_installed"; path?: string };
  skill: { state: "current" | "outdated" | "not_installed"; path?: string };
}

/** The dialog shows while this holds where things stand. */
const status = signal<SetupStatus | null>(null);

/** Reads where things stand (off the UI thread: on Windows it asks PowerShell), then opens the dialog. */
export function openSetup() {
  call<SetupStatus>("shell.setupStatus").then(
    (found) => status.set(found),
    (error) => toastError((error as NativeError).message),
  );
}

/** Why the command was not installed, in the window's words where it has some. */
export function commandFailure(error: NativeError): string {
  switch (error.kind) {
    case "no_program":
      return tr("shell.setup.no_program");
    case "move_to_applications":
      return tr("setup.error.move_to_applications");
    case "not_ours":
      return trf("setup.error.not_ours", String(error.detail.path ?? ""));
    case "cancelled":
      return tr("setup.error.cancelled");
    default:
      return error.message;
  }
}

async function installCommand() {
  status.set(null);
  try {
    const installed = await call<{ path: string; needsPath: boolean }>("shell.installCommand");
    if (installed.needsPath) toast(trf("notify.setup.command_needs_path", installed.path), { kind: "warning" });
    else toast(tr("notify.setup.command_installed"), { kind: "success" });
  } catch (error) {
    toastError(trf("notify.setup.command_failed", commandFailure(error as NativeError)));
  }
}

async function installSkill() {
  status.set(null);
  try {
    toast(trf("notify.setup.skill_installed", await call<string>("shell.installSkill")), { kind: "success" });
  } catch (error) {
    toastError(trf("notify.setup.skill_failed", (error as NativeError).message));
  }
}

async function copyBrief(installed: boolean) {
  try {
    await Clipboard.writeText(await call<string>("shell.agentPrompt", { installed }));
    toast(tr("notify.setup.prompt_copied"), { kind: "success" });
  } catch (error) {
    toastError((error as NativeError).message);
  }
}

/** A section: its title, a muted line saying what it is for, then its rows. */
function Section(props: { title: string; description: string; children: JSX.Element }) {
  return (
    <View class="gap-3">
      <View class="gap-1">
        <Text class="text-sm font-semibold text-foreground">{props.title}</Text>
        <Text class="text-sm text-muted-foreground">{props.description}</Text>
      </View>
      {props.children}
    </View>
  );
}

/** What a thing is on the left, the action for it (if any) on the right. */
function Row(props: { children: JSX.Element; action?: JSX.Element }) {
  return (
    <View class="flex-row items-center justify-between gap-3">
      <View class="min-w-0 flex-1">{props.children}</View>
      {props.action}
    </View>
  );
}

/** A status line: a check when done, so the state is not carried by the text color alone. */
function Status(props: { text: string; ok: boolean; testID?: string }) {
  return (
    <View class="flex-row items-center gap-1" testID={props.testID}>
      <If when={props.ok}>
        <Icon name={CircleCheck} size={12} tone="success" />
      </If>
      <Text class={`min-w-0 shrink text-xs line-clamp-1 ${props.ok ? "text-success" : "text-muted-foreground"}`}>{props.text}</Text>
    </View>
  );
}

function commandText(command: SetupStatus["command"]): string {
  if (command.state === "installed") return trf("setup.command.installed", command.path ?? "");
  if (command.state === "elsewhere") return trf("setup.command.elsewhere", command.path ?? "");
  return tr("setup.command.not_installed");
}

const SKILL_TEXT: Record<SetupStatus["skill"]["state"], string> = {
  current: "setup.ai.claude.installed",
  outdated: "setup.ai.claude.outdated",
  not_installed: "setup.ai.claude.missing",
};

function Body(props: { found: SetupStatus }) {
  const commandDone = () => props.found.command.state === "installed";
  const skillDone = () => props.found.skill.state === "current";
  return (
    <View class="gap-4 pb-3">
      <Section title={tr("setup.command.heading")} description={tr("setup.command.description")}>
        <Row
          action={
            // The first step not yet done is the one primary action in the dialog.
            <Button
              size="sm"
              variant={commandDone() ? "outline" : "primary"}
              label={tr(commandDone() ? "setup.command.reinstall" : "setup.command.install")}
              onPress={() => void installCommand()}
              testID="install-command"
            />
          }
        >
          <Status text={commandText(props.found.command)} ok={commandDone()} testID="command-status" />
        </Row>
      </Section>
      <Separator />
      <Section title={tr("setup.ai.heading")} description={tr("setup.ai.description")}>
        <Row
          action={
            // Nothing to do when the skill is current; the check beside it says so.
            <If when={!skillDone()}>
              <Button
                size="sm"
                variant={commandDone() ? "primary" : "outline"}
                label={tr(props.found.skill.state === "not_installed" ? "setup.ai.claude.install" : "setup.ai.claude.update")}
                onPress={() => void installSkill()}
                testID="install-skill"
              />
            </If>
          }
        >
          <Text class="text-sm text-foreground">{tr("setup.ai.claude")}</Text>
          <Status text={tr(SKILL_TEXT[props.found.skill.state])} ok={skillDone()} testID="skill-status" />
        </Row>
        <Row action={<IconButton size="sm" variant="outline" icon={Copy} label={tr("setup.ai.other.copy")} onPress={() => void copyBrief(commandDone())} testID="copy-brief" />}>
          <Text class="text-sm text-foreground">{tr("setup.ai.other")}</Text>
          <Text class="text-xs text-muted-foreground">{tr("setup.ai.other.description")}</Text>
        </Row>
      </Section>
    </View>
  );
}

export function SetupDialog() {
  return (
    <Dialog open={status() !== null} onClose={() => status.set(null)} title={tr("setup.title")} width={design(DIALOG_WIDTH)} testID="setup-dialog">
      <If when={status()}>{(found) => <Body found={found()} />}</If>
    </Dialog>
  );
}
