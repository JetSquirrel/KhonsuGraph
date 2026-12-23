/** Small pieces the canvas's toolbar and inspector share. */
import { signal, Text, View } from "nsh";
import { Menu, MenuItem, MenuSeparator } from "nsh/base";
import { Check, ChevronDown } from "nsh-icon-lucide";
import { tr, trf } from "../i18n";
import { Button, Icon } from "../ui";
import type { Line } from "./explorer";

/** A `Line` in the window's language. */
export function say(line: Line): string {
  if (line.key === undefined) return line.text ?? "";
  return line.args && line.args.length > 0 ? trf(line.key, ...line.args) : tr(line.key);
}

export interface CheckItem {
  id: string;
  label: string;
  checked: boolean;
  /** A line above this item. */
  separated?: boolean;
}

/** A small button that opens a menu of checkable choices: the grouping property, the relationship types to follow. */
export function CheckMenu(props: { label: string; items: CheckItem[]; onSelect: (id: string) => void; testID: string }) {
  const open = signal(false);
  return (
    <Menu
      open={open()}
      onOpenChange={(e) => open.set(e.open)}
      placement="bottom"
      align="start"
      offset={4}
      popupClass="rounded-lg border border-border bg-popover p-1 shadow-lg"
      popupStyle={{ minWidth: 180, maxHeight: 420 }}
      trigger={<Button size="sm" variant="outline" label={props.label} trailingIcon={ChevronDown} selected={open()} testID={props.testID} />}
    >
      <Each of={props.items} key={(item) => item.id}>
        {(item) => (
          <View>
            <If when={item().separated}>
              <MenuSeparator class="my-1 h-px bg-border" />
            </If>
            <MenuItem
              testID={`${props.testID}-${item().id}`}
              accessibilityLabel={item().label}
              checked={item().checked}
              onSelect={() => props.onSelect(item().id)}
              class="flex-row items-center gap-2 rounded-md px-2 py-1.5 hover:bg-accent focus:bg-accent"
            >
              <View class="w-3.5">
                <If when={item().checked}>
                  <Icon name={Check} size={14} tone="primary" />
                </If>
              </View>
              <Text class="shrink text-sm text-popover-foreground line-clamp-1">{item().label}</Text>
            </MenuItem>
          </View>
        )}
      </Each>
    </Menu>
  );
}
