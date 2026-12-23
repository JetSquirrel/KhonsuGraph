/** A menu of the app's own rows, opened by its trigger: the title bar's Open, New and interface size menus. */
import { signal, Text, View, type JSX } from "nsh";
import { Menu, MenuItem, MenuSeparator } from "nsh/base";
import { Check } from "nsh-icon-lucide";
import { Icon } from "../ui";

export interface PopMenuItem {
  id: string;
  label: string;
  /** Set (true or false) for a choice among several: a check shows the chosen one. */
  checked?: boolean;
  /** A line above this item. */
  separated?: boolean;
  onSelect: () => void;
}

export function PopMenu(props: {
  /** Read on each opening, so the menu follows the state it shows. */
  items: () => PopMenuItem[];
  /** What opens it; `open` says whether the menu is showing. */
  trigger: (open: boolean) => JSX.Element;
  align?: "start" | "end";
  testID?: string;
}) {
  const open = signal(false);
  const checkable = () => props.items().some((item) => item.checked !== undefined);
  return (
    <Menu
      open={open()}
      onOpenChange={(e) => open.set(e.open)}
      placement="bottom"
      align={props.align ?? "start"}
      offset={4}
      popupClass="rounded-lg border border-border bg-popover p-1 shadow-lg"
      popupStyle={{ minWidth: 200 }}
      trigger={<View testID={props.testID}>{props.trigger(open())}</View>}
    >
      <Each of={props.items()} key={(item) => item.id}>
        {(item) => (
          <View>
            <If when={item().separated}>
              <MenuSeparator class="my-1 h-px bg-border" />
            </If>
            <MenuItem
              testID={`menu-${item().id}`}
              accessibilityLabel={item().label}
              checked={item().checked}
              onSelect={() => item().onSelect()}
              class="h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-accent focus:bg-accent"
            >
              <If when={checkable()}>
                <View class="w-4">
                  <If when={item().checked}>
                    <Icon name={Check} size={14} />
                  </If>
                </View>
              </If>
              <Text class="text-sm text-popover-foreground line-clamp-1">{item().label}</Text>
            </MenuItem>
          </View>
        )}
      </Each>
    </Menu>
  );
}
