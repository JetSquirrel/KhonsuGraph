/**
 * Icons: Lucide, drawn by nsh-icon in a theme color.
 *
 *   import { Search } from "nsh-icon-lucide";
 *   <Icon name={Search} tone="muted-foreground" />
 */
import { Icon as BaseIcon } from "nsh-icon";

/** An icon of a set (`import { Search } from "nsh-icon-lucide"`), or any SVG `data:` URI drawn with `currentColor`. */
export type IconName = string;

export type IconTone =
  | "foreground"
  | "muted-foreground"
  | "primary"
  | "primary-foreground"
  | "secondary-foreground"
  | "accent-foreground"
  | "destructive"
  | "destructive-foreground"
  | "success"
  | "warning";

const TONE: Record<IconTone, string> = {
  foreground: "text-foreground",
  "muted-foreground": "text-muted-foreground",
  primary: "text-primary",
  "primary-foreground": "text-primary-foreground",
  "secondary-foreground": "text-secondary-foreground",
  "accent-foreground": "text-accent-foreground",
  destructive: "text-destructive",
  "destructive-foreground": "text-destructive-foreground",
  success: "text-success",
  warning: "text-warning",
};

export function Icon(props: { name: IconName; size?: number; tone?: IconTone; class?: string; strokeWidth?: number; label?: string }) {
  return (
    <BaseIcon
      icon={props.name}
      size={props.size ?? 16}
      strokeWidth={props.strokeWidth}
      label={props.label}
      class={`${TONE[props.tone ?? "foreground"]} ${props.class ?? ""}`}
    />
  );
}
