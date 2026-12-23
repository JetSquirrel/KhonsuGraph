/** What the window says in passing: a stack in the bottom right corner, newest last. */
import { Text, View } from "nsh";
import { X } from "nsh-icon-lucide";
import { dismissToast, toasts, type Toast } from "../store/app";
import { tr } from "../i18n";
import { Button, IconButton } from "./Button";

const EDGE: Record<Toast["kind"], string> = {
  info: "border-border",
  success: "border-success",
  warning: "border-warning",
  error: "border-destructive",
};

export function Toasts() {
  return (
    <View class="absolute bottom-10 right-4 w-96 gap-2" style={{ pointerEvents: "box-none" }}>
      <Each of={toasts()} key={(t) => t.id}>
        {(t) => (
          <View testID={`toast-${t().kind}`} role="alert" class={`flex-row items-start gap-2 rounded-lg border bg-popover p-3 shadow-lg ${EDGE[t().kind]}`}>
            <View class="flex-1 gap-1">
              <If when={t().title}>
                <Text class="text-sm font-semibold text-popover-foreground">{t().title}</Text>
              </If>
              <Text class="text-sm text-popover-foreground select-text">
                {t().message}
              </Text>
              <If when={t().action}>
                {(action) => (
                  <Button
                    size="sm"
                    variant="outline"
                    class="mt-1 self-start"
                    label={action().label}
                    onPress={() => {
                      action().onPress();
                      dismissToast(t().id);
                    }}
                  />
                )}
              </If>
            </View>
            <IconButton icon={X} size="sm" label={tr("common.close")} onPress={() => dismissToast(t().id)} />
          </View>
        )}
      </Each>
    </View>
  );
}
