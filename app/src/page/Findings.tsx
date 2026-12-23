/**
 * What a page shows of an investigation report, and the steps it lists.
 *
 * Findings come from the report's own file, never from the page's text, so each keeps its evidence: a
 * press on one opens the path it walks, the conditions checked, what is not known, and the records it
 * rests on. Whether the run looked everywhere, and whether the file is as it was written, is said first.
 */
import { computed, Scroll, signal, Text, View, type JSX } from "nsh";
import { Button as BaseButton } from "nsh/base";
import { ChevronDown, ChevronRight, CircleX, TriangleAlert } from "nsh-icon-lucide";
import { tr, trf } from "../i18n";
import { Badge, Button, Icon } from "../ui";
import { CARD_INSET } from "./layout";
import type { Block, Finding, PageStore } from "./store";

/** Findings drawn at first, and added by each press of the button under them. */
const AT_ONCE = 50;

export function FindingsPanel(props: { store: PageStore; block: Block }): JSX.Element {
  const read = () => props.store.report();
  const report = () => {
    const now = read();
    return now && "shown" in now ? now.shown : null;
  };
  const failure = () => {
    const now = read();
    return now && "error" in now ? now.error : null;
  };
  const limit = signal(AT_ONCE);
  const open = signal<ReadonlySet<string>>(new Set());
  const findings = computed<Finding[]>(() => {
    const all = report()?.findings ?? [];
    const only = props.block.only;
    if (only.length === 0) return all;
    // In the order the page names them: which comes first is the page's to say.
    const byId = new Map(all.map((finding) => [finding.id, finding]));
    return only.flatMap((id) => byId.get(id) ?? []);
  });
  const missing = () => (report() ? props.block.only.filter((id) => !report()!.findings.some((finding) => finding.id === id)) : []);
  const toggle = (id: string) => {
    const next = new Set(open());
    if (!next.delete(id)) next.add(id);
    open.set(next);
  };
  return (
    <View class="flex-1 min-h-0" testID={`page-findings-${props.block.name}`}>
      <View class="flex-row items-center gap-2 pt-3 pb-2 pr-24" style={{ paddingLeft: CARD_INSET }}>
        <Text class="shrink text-base font-medium text-foreground line-clamp-1">{props.block.title || report()?.name || props.block.name}</Text>
        <If when={report()}>
          <Text class="text-sm text-muted-foreground">{String(findings().length)}</Text>
        </If>
      </View>
      <Scroll class="flex-1 min-h-0">
        <View class="gap-2 pb-3" style={{ paddingHorizontal: CARD_INSET }}>
          <If when={failure()}>
            {(message) => <Said icon={CircleX} tone="destructive" title={tr("page.report.unreadable")} lines={[message()]} testID="page-report-error" />}
          </If>
          <If when={(report()?.problems.length ?? 0) > 0}>
            <Said icon={TriangleAlert} tone="destructive" title={tr("page.report.changed")} lines={report()?.problems ?? []} testID="page-report-problems" />
          </If>
          <If when={report() !== null && !report()!.complete}>
            <Said icon={TriangleAlert} tone="warning" title={tr("page.report.incomplete")} lines={report()?.gaps ?? []} testID="page-report-gaps" />
          </If>
          <If when={missing().length > 0}>
            <Said icon={TriangleAlert} tone="warning" title={tr("page.report.missing")} lines={missing()} testID="page-report-missing" />
          </If>
          <Each of={findings().slice(0, limit())} key={(finding) => finding.id}>
            {(finding) => <FindingRow finding={finding()} open={open().has(finding().id)} onToggle={() => toggle(finding().id)} />}
          </Each>
          <If when={findings().length > limit()}>
            <Button size="sm" variant="ghost" label={trf("page.report.more", findings().length - limit())} onPress={() => limit.update((n) => n + AT_ONCE)} testID="page-findings-more" />
          </If>
          <If when={report() !== null && findings().length === 0 && missing().length === 0}>
            <Text class="text-sm text-muted-foreground">{tr("page.report.none")}</Text>
          </If>
        </View>
      </Scroll>
    </View>
  );
}

function Said(props: { icon: string; tone: "warning" | "destructive"; title: string; lines: string[]; testID: string }) {
  return (
    <View class={`flex-row gap-2 rounded-(--radius) p-2 ${props.tone === "warning" ? "bg-warning/10" : "bg-destructive/10"}`} testID={props.testID}>
      <Icon name={props.icon} size={14} tone={props.tone} />
      <View class="min-w-0 flex-1 gap-0.5">
        <Text class="text-sm font-medium text-foreground">{props.title}</Text>
        <Each of={props.lines}>{(line) => <Text class="text-xs text-muted-foreground">{line()}</Text>}</Each>
      </View>
    </View>
  );
}

function FindingRow(props: { finding: Finding; open: boolean; onToggle: () => void }) {
  const finding = () => props.finding;
  return (
    <View class="rounded-(--radius) border border-border" testID={`page-finding-${finding().id}`}>
      <BaseButton
        onPress={props.onToggle}
        accessibilityLabel={finding().name}
        accessibilityState={{ expanded: props.open }}
        testID={`page-finding-open-${finding().id}`}
        class="flex-row items-start gap-2 rounded-(--radius) p-2 hover:bg-accent"
      >
        <View class="pt-0.5">
          <Icon name={props.open ? ChevronDown : ChevronRight} size={14} tone="muted-foreground" />
        </View>
        <View class="min-w-0 flex-1 gap-1">
          <View class="flex-row flex-wrap items-center gap-2">
            <Text class="shrink text-sm font-medium text-foreground">{finding().name}</Text>
            <If when={finding().verdict}>{(verdict) => <Badge text={verdict()} />}</If>
            {/* What a source reported is not the same as what was worked out from it. */}
            <Badge variant="outline" text={tr(finding().class === "derived" ? "page.finding.derived" : "page.finding.observation")} />
          </View>
          <If when={finding().summary !== finding().name}>
            <Text class="text-xs text-muted-foreground">{finding().summary}</Text>
          </If>
        </View>
      </BaseButton>
      <If when={props.open}>
        <View class="gap-3 border-t border-border p-3" testID={`page-finding-detail-${finding().id}`}>
          <Part title={tr("page.finding.values")} lines={finding().values.map(([key, value]) => `${key} = ${value}`)} />
          <Part
            title={finding().confidence ? `${tr("page.finding.path")} · ${finding().confidence}` : tr("page.finding.path")}
            lines={finding().hops.map((hop, ix) => `${ix + 1}. ${hop}`)}
          />
          <Part title={tr("page.finding.conditions")} lines={finding().conditions.map((c) => [`${c.statement}: ${c.status}`, c.detail].filter(Boolean).join(". "))} />
          <Part title={tr("page.finding.unknowns")} lines={finding().unknowns} />
          <Part title={tr("page.finding.assumptions")} lines={finding().assumptions} />
          <Part
            title={tr("page.finding.evidence")}
            lines={finding().evidence.map((record) => {
              const said = record.properties.map(([key, value]) => `${key}=${value}`).join(", ");
              return [`${record.types} ${record.id}`, record.source, said].filter(Boolean).join(" · ");
            })}
          />
          <Text class="text-xs text-muted-foreground select-text">{`${finding().rule} · ${finding().id}`}</Text>
        </View>
      </If>
    </View>
  );
}

function Part(props: { title: string; lines: string[] }) {
  return (
    <If when={props.lines.length > 0}>
      <View class="gap-1">
        <Text class="text-xs font-medium text-foreground">{props.title}</Text>
        <Each of={props.lines}>
          {(line) => (
            <Text class="text-xs text-muted-foreground select-text">
              {line()}
            </Text>
          )}
        </Each>
      </View>
    </If>
  );
}

/** What to do next, first thing first. */
export function StepsPanel(props: { block: Block }): JSX.Element {
  return (
    <Scroll class="flex-1 min-h-0">
      <View class="gap-1.5 py-3" style={{ paddingHorizontal: CARD_INSET }} testID={`page-steps-${props.block.name}`}>
        <If when={props.block.title !== ""}>
          <Text class="pb-1 text-base font-medium text-foreground line-clamp-1">{props.block.title}</Text>
        </If>
        <Each of={props.block.items}>
          {(item, ix) => (
            <View class="flex-row gap-2">
              <Text class="w-5 text-right text-sm text-muted-foreground">{`${ix() + 1}.`}</Text>
              <Text class="min-w-0 flex-1 text-sm text-foreground select-text">
                {item()}
              </Text>
            </View>
          )}
        </Each>
      </View>
    </Scroll>
  );
}
