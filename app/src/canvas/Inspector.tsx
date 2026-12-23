/**
 * The inspector beside the canvas: the selected node or relationship, Path Explorer, the analyses
 * plugins offer for it, its evidence and its properties.
 */
import { Scroll, Text, View } from "nsh";
import { Minus, Plus } from "nsh-icon-lucide";
import { language, tr, trf } from "../i18n";
import { design } from "../shell/scale";
import type { GraphEdge, GraphNode } from "../types";
import { Button, IconButton, Separator, Spinner, Swatch } from "../ui";
import type { GraphCanvasModel, Inspected } from "./canvas";
import { analysisText, appliesTo, findingsFor, ruleText, statusKey, verdictText, type Direction, type Finding, type Offered } from "./explorer";
import { toJson } from "../native";
import { firstLabel, valueText } from "./nodes";
import * as palette from "./palette";
import { CheckMenu, say } from "./parts";

const MONO = "font-mono select-text";
const NOTE = "text-xs text-muted-foreground";
const WARNING = "text-xs text-warning";
const HEADING = "text-sm font-semibold text-foreground";
const SUBHEADING = "pt-1 text-xs font-semibold text-foreground";

export function Inspector(props: { canvas: GraphCanvasModel }) {
  const canvas = props.canvas;
  const node = (): GraphNode | null => {
    const id = canvas.selectedNode();
    return id === null ? null : (canvas.node(id) ?? null);
  };
  const edge = (): GraphEdge | null => {
    const selected = canvas.selected();
    return selected?.kind === "edge" ? (canvas.edge(selected.id) ?? null) : null;
  };
  // Provenance last: it says where a value came from, not what it is.
  const rows = () =>
    Object.entries(canvas.inspection()?.properties ?? {}).sort(([a], [b]) => {
      const [pa, pb] = [a.startsWith("khonsu_"), b.startsWith("khonsu_")];
      return pa === pb ? (a < b ? -1 : a > b ? 1 : 0) : pa ? 1 : -1;
    });
  const analyses = () => {
    const selected = node();
    if (!selected) return [];
    return canvas
      .explored()
      .analyses.map((offered, section) => ({ offered, section }))
      .filter(({ offered }) => appliesTo(offered, selected.labels));
  };

  return (
    <If when={node() ?? edge()}>
      <View class="h-full flex-none border-l border-border bg-background" style={{ width: design(280) }} testID="inspector">
        <Scroll class="flex-1">
          <View class="gap-2 p-3">
            <If when={node()}>
              {(n) => (
                <View class="flex-row items-center gap-2">
                  <Swatch color={palette.labelColor(firstLabel(n()))} size={12} />
                  <Text class="shrink font-semibold text-foreground" testID="inspector-title">{`${n().labels.join(":")} #${n().id}`}</Text>
                </View>
              )}
            </If>
            <If when={edge()}>
              {(e) => (
                <View class="gap-2">
                  <Text class="font-semibold text-foreground" testID="inspector-title">{`→ ${e().rel_type} #${e().id}`}</Text>
                  <Text class={`${NOTE} ${MONO}`} testID="inspector-ends">{`#${e().source} → #${e().target}`}</Text>
                </View>
              )}
            </If>
            {/* Above the properties: a node can have enough of them to push a walk's result out of sight. */}
            <If when={node()}>
              {(n) => (
                <View class="gap-2">
                  <PathExplorer canvas={canvas} node={n().id} />
                  <Separator />
                </View>
              )}
            </If>
            <If when={analyses().length > 0 ? node() : null}>
              {(n) => (
                <View class="gap-2">
                  <Each of={analyses()} key={(a) => a.offered.key}>
                    {(a) => <Analysis canvas={canvas} offered={a().offered} section={a().section} node={n().id} />}
                  </Each>
                  <Separator />
                </View>
              )}
            </If>
            <If when={canvas.inspection()}>
              {(inspected) => (
                <View class="gap-2">
                  <Evidence canvas={canvas} record={inspected().evidence} />
                  <Separator />
                </View>
              )}
            </If>
            <Each of={rows()} key={([key]) => key}>
              {(row) => (
                <View class={row()[0].startsWith("khonsu_") ? "opacity-60" : ""} testID={`property-${row()[0]}`}>
                  <Text class={`${NOTE} ${MONO}`}>{row()[0]}</Text>
                  <Text class={`text-sm text-foreground ${MONO}`}>
                    {valueText(row()[1])}
                  </Text>
                </View>
              )}
            </Each>
            <If when={node()}>
              {(n) => (
                <View class="flex-row items-center gap-2">
                  <IconButton
                    icon={Plus}
                    variant="outline"
                    label={tr("canvas.expand")}
                    disabled={canvas.expanding()}
                    onPress={() => canvas.expand(n().id)}
                    testID="expand-node"
                  />
                  <If when={canvas.expanding()}>
                    <Spinner />
                  </If>
                </View>
              )}
            </If>
          </View>
        </Scroll>
      </View>
    </If>
  );
}

/** Where the selected record came from, with what is missing stated. */
function Evidence(props: { canvas: GraphCanvasModel; record: Inspected["evidence"] }) {
  return (
    <View class="gap-1" testID="evidence">
      <Text class={HEADING}>{tr("evidence.title")}</Text>
      <Each of={props.record.rows} key={([key]) => key}>
        {(row) => (
          <View testID={`evidence-row-${row()[0]}`}>
            <Text class={NOTE}>{tr(row()[0])}</Text>
            <Text class={`text-xs ${MONO} ${row()[1].key === "evidence.unknown" ? "text-muted-foreground" : "text-foreground"}`}>
              {`${row()[1].key ? tr(row()[1].key as string) : ""}${row()[1].text}`}
            </Text>
          </View>
        )}
      </Each>
      <If when={!props.record.stable}>
        <Text class={WARNING}>{tr("evidence.not_stable")}</Text>
      </If>
      <If when={props.record.redacted.length > 0}>
        <Text class={WARNING}>{trf("evidence.redacted", props.record.redacted.join(", "))}</Text>
      </If>
      <Button size="sm" variant="outline" class="self-start" label={tr("evidence.copy")} onPress={() => props.canvas.copy(props.record.copy)} testID="evidence-copy" />
    </View>
  );
}

const WAYS: { direction: Direction; key: string }[] = [
  { direction: "out", key: "explore.out" },
  { direction: "in", key: "explore.in" },
  { direction: "both", key: "explore.both" },
];

/** What to walk from the selected node, the walk's answer, and the path it took here. */
function PathExplorer(props: { canvas: GraphCanvasModel; node: number }) {
  const canvas = props.canvas;
  const explorer = () => canvas.explored();
  const running = () => explorer().running !== null;
  const path = () => (explorer().walk ? (canvas.inspection()?.path ?? []) : []);
  const pathCopy = () => canvas.inspection()?.pathCopy ?? null;
  const typesLabel = () => (explorer().types.length === 0 ? tr("explore.types_all") : trf("explore.types_some", explorer().types.length));

  return (
    <View class="mt-1 gap-1.5 border-t border-border pt-2" testID="path-explorer">
      <Text class={HEADING}>{tr("explore.title")}</Text>
      <View class="flex-row gap-1">
        <Each of={WAYS} key={(way) => way.direction}>
          {(way) => (
            <Button
              size="sm"
              variant={explorer().direction === way().direction ? "primary" : "outline"}
              label={tr(way().key)}
              onPress={() => canvas.setDirection(way().direction)}
              testID={`explore-${way().direction}`}
            />
          )}
        </Each>
      </View>
      <View class="flex-row items-center gap-1">
        <IconButton size="sm" variant="outline" icon={Minus} label={tr("explore.fewer_hops")} onPress={() => canvas.changeHops(-1)} testID="explore-fewer" />
        <Text class="text-xs text-foreground" testID="explore-hops">
          {trf("explore.hops", explorer().maxHops)}
        </Text>
        <IconButton size="sm" variant="outline" icon={Plus} label={tr("explore.more_hops")} onPress={() => canvas.changeHops(1)} testID="explore-more" />
      </View>
      <View class="flex-row">
        <CheckMenu
          label={typesLabel()}
          items={explorer().available.map((name) => ({ id: name, label: name, checked: explorer().types.includes(name) }))}
          onSelect={(name) => canvas.toggleType(name)}
          testID="explore-types"
        />
      </View>
      <View class="flex-row items-center gap-1">
        <Button
          size="sm"
          variant="outline"
          label={tr(explorer().starts.includes(props.node) ? "explore.remove_start" : "explore.add_start")}
          onPress={() => canvas.toggleStart(props.node)}
          testID="explore-start"
        />
        <If when={explorer().starts.length > 0}>
          <Text class={NOTE} testID="explore-starts">
            {trf("explore.starts", explorer().starts.length)}
          </Text>
        </If>
      </View>
      <View class="flex-row flex-wrap items-center gap-1">
        <Button size="sm" variant="primary" label={tr("explore.run")} disabled={running()} onPress={() => canvas.explore()} testID="explore-run" />
        <Button size="sm" variant="outline" label={tr("investigation.save")} onPress={() => void canvas.saveInvestigation(props.node)} testID="investigation-save" />
        <If when={running()}>
          <Spinner />
          <Button size="sm" variant="outline" label={tr("explore.cancel")} onPress={() => canvas.cancelExplore()} testID="explore-cancel" />
        </If>
      </View>
      <View testID="explore-status">
        <Each of={explorer().statusLines()} key="index">
          {(line) => <Text class={line().warn ? WARNING : NOTE}>{say(line())}</Text>}
        </Each>
      </View>
      <If when={path().length > 0}>
        <View class="gap-1" testID="explore-path">
          <Text class={SUBHEADING}>{tr("explore.path")}</Text>
          <Each of={path()} key="index">
            {(hop) => (
              <Text class={`text-xs text-foreground ${MONO}`}>
                {hop()}
              </Text>
            )}
          </Each>
          <Text class={NOTE}>{tr("explore.candidate")}</Text>
          <If when={pathCopy()}>
            {(copy) => (
              <Button size="sm" variant="outline" class="self-start" label={tr("evidence.copy_path")} onPress={() => canvas.copy(copy())} testID="evidence-copy-path" />
            )}
          </If>
          <If when={!canvas.pathView()}>
            <Button size="sm" variant="outline" class="self-start" label={tr("explore.show_path")} onPress={() => void canvas.showPath(props.node)} testID="explore-show-path" />
          </If>
        </View>
      </If>
    </View>
  );
}

/**
 * What one analysis says about the selected node, and why. All its words come from the plugin; none
 * apply unless a plugin declared this node's label.
 */
function Analysis(props: { canvas: GraphCanvasModel; offered: Offered; section: number; node: number }) {
  const canvas = props.canvas;
  const info = () => props.offered.info;
  const key = () => props.offered.key;
  const run = () => canvas.explored().reports.get(key()) ?? null;
  const checking = () => canvas.explored().checking.has(key());
  const failure = () => canvas.explored().analysisErrors.get(key()) ?? null;
  const findings = (): Finding[] | null => {
    const report = run()?.report;
    const resource = canvas.inspection()?.evidence.id;
    return report && resource !== undefined ? findingsFor(report, resource) : null;
  };
  const claim = () => analysisText(info(), language(), "claim", info().claim ?? "");
  const label = () => tr(checking() ? "analysis.stop" : run() ? "analysis.recheck" : "analysis.check");

  return (
    <View class="gap-1" testID={`analysis-${props.section}`}>
      <Text class={HEADING}>{analysisText(info(), language(), "title", info().title)}</Text>
      <View class="flex-row items-center gap-2">
        <Button size="sm" variant="outline" label={label()} onPress={() => canvas.checkAnalysis(props.offered)} testID={`analysis-check-${props.section}`} />
        <If when={checking()}>
          <Spinner />
        </If>
      </View>
      <If when={failure()}>{(error) => <Text class={WARNING}>{trf("analysis.failed", error())}</Text>}</If>
      <If when={run() !== null && claim() !== ""}>
        <Text class={NOTE}>{claim()}</Text>
      </If>
      <If when={run() !== null && !run()?.report.complete}>
        <Text class={WARNING}>{tr("analysis.incomplete")}</Text>
      </If>
      <If when={findings()?.length === 0}>
        <Text class={NOTE}>{tr("analysis.none")}</Text>
      </If>
      <Each of={findings() ?? []} key={(finding) => finding.finding_id}>
        {(finding, ix) => <FindingCard canvas={canvas} offered={props.offered} finding={finding()} id={`${props.section}-${ix()}`} node={props.node} />}
      </Each>
    </View>
  );
}

function FindingCard(props: { canvas: GraphCanvasModel; offered: Offered; finding: Finding; id: string; node: number }) {
  const canvas = props.canvas;
  const info = () => props.offered.info;
  const finding = () => props.finding;
  const quiet = () => info().verdicts.find((verdict) => verdict.id === finding().verdict)?.tone === "quiet";
  // Offered again only when another path is showing: Back would otherwise step through the same view twice.
  const drawable = () => {
    const walk = canvas.explored().reports.get(props.offered.key)?.walks[finding().finding_id];
    return walk !== undefined && walk.hops.length > 0 && !canvas.showingFinding(props.offered.key, finding().finding_id);
  };

  return (
    <View class="gap-1 pt-1" testID={`finding-${props.id}`}>
      <Text class={`text-xs font-semibold ${quiet() ? "text-muted-foreground" : "text-warning"}`}>{verdictText(info(), language(), finding().verdict)}</Text>
      <Text class="text-xs text-foreground">{ruleText(info(), language(), finding().rule_id)}</Text>
      <Text class={`${NOTE} ${MONO}`}>{finding().rule_id}</Text>
      <Each of={finding().conditions} key="index">
        {(condition) => (
          <View>
            <Text class="text-xs text-foreground">
              {`${tr(statusKey(condition().status))} · ${analysisText(info(), language(), `condition.${condition().id}`, condition().statement)}`}
            </Text>
            <Text class={condition().status === "met" ? NOTE : WARNING}>{condition().detail}</Text>
            <Each of={condition().fields.filter((field) => field.value.status === "known")} key="index">
              {(field) => {
                const value = () => {
                  const v = field().value;
                  return v.status === "known" ? valueText(v.value) : "";
                };
                return <Text class={`${NOTE} ${MONO}`}>{`${field().source_field} = ${value()}`}</Text>;
              }}
            </Each>
          </View>
        )}
      </Each>
      <If when={finding().path}>
        {(path) => (
          <View class="gap-1">
            <Text class={SUBHEADING}>{tr("explore.path")}</Text>
            <Each of={path().hops} key="index">
              {(hop) => <Text class={`text-xs text-foreground ${MONO}`}>{hop()}</Text>}
            </Each>
          </View>
        )}
      </If>
      <Text class={SUBHEADING}>{tr("analysis.assumptions")}</Text>
      <Each of={finding().assumptions} key="index">
        {(text) => <Text class={NOTE}>{text()}</Text>}
      </Each>
      <View class="flex-row flex-wrap gap-1">
        <If when={drawable()}>
          <Button
            size="sm"
            variant="outline"
            label={tr("analysis.show_path")}
            onPress={() => canvas.showFinding(props.offered.key, finding().finding_id, props.node)}
            testID={`analysis-path-${props.id}`}
          />
        </If>
        <Button
          size="sm"
          variant="outline"
          label={tr("analysis.copy")}
          onPress={() => canvas.copy(toJson(finding(), 2))}
          testID={`analysis-copy-${props.id}`}
        />
      </View>
    </View>
  );
}
