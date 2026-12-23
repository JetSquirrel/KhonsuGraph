/** A dialog over the window: a title, a body, and a row of buttons at its foot. */
import { Text, View, type JSX } from "nsh";
import { Dialog as BaseDialog } from "nsh/base";
import { X } from "nsh-icon-lucide";
import { tr } from "../i18n";
import { IconButton } from "./Button";

export function Dialog(props: {
  open: boolean;
  /** Asked to close: Escape, the backdrop, or the close button. */
  onClose: () => void;
  title: string;
  /** A line under the title. */
  description?: string;
  children: JSX.Element;
  /** The buttons at the foot, laid out in a row from the end. */
  footer?: JSX.Element;
  width?: number;
  /** A fixed height; without it the dialog is as tall as its content. */
  height?: number;
  /** Stays open on Escape and on a press outside: a step the person must answer. */
  modal?: boolean;
  testID?: string;
}) {
  return (
    <BaseDialog
      open={props.open}
      onOpenChange={(e) => {
        if (!e.open) props.onClose();
      }}
      closeOnEscape={!props.modal}
      closeOnBackdropPress={!props.modal}
      accessibilityLabel={props.title}
      animation="fade"
      backdropClass="bg-scrim"
      class="m-auto overflow-hidden rounded-xl border border-border bg-popover shadow-xl"
      style={{ width: props.width ?? 520, maxWidth: "94%", height: props.height, maxHeight: "90%" }}
      testID={props.testID}
    >
      <View class="flex-row items-start gap-3 px-5 pb-2 pt-4">
        <View class="flex-1 gap-1">
          <Text class="text-base font-semibold text-popover-foreground">{props.title}</Text>
          <If when={props.description}>
            <Text class="text-sm text-muted-foreground">{props.description}</Text>
          </If>
        </View>
        <IconButton icon={X} size="sm" label={tr("common.close")} onPress={props.onClose} />
      </View>
      <View class="min-h-0 shrink gap-3 px-5 py-2">{props.children}</View>
      <If when={props.footer}>
        <View class="flex-row items-center justify-end gap-2 px-5 pb-4 pt-2">{props.footer}</View>
      </If>
    </BaseDialog>
  );
}
