/** The sidebar: the open graph's schema (labels, relationship types, tables), its data sources, and the query history. */
import { cleanup, Scroll, signal, Text, View, type JSX } from "nsh";
import { Button as BaseButton } from "nsh/base";
import { ChevronDown, ChevronRight, Download, Inbox, Pencil, Play, Plus, RotateCw, Shapes, Trash2 } from "nsh-icon-lucide";
import { labelColor } from "../canvas/palette";
import { tr, trf } from "../i18n";
import { call } from "../native";
import { fullSyncSource, openAddSource, openEditSource, removeSource, syncSource } from "../sources/flow";
import { timeAgo, type LastSync } from "../sources/model";
import { graph, history, onGraphChanged, ontology, readOnly, reloadLists, reloadSchema, schema, schemaError, sources, syncing } from "../store/app";
import { insertQuery } from "../store/workspace";
import type { HistoryEntry, Language, Source } from "../types";
import { Button, Icon, IconButton, Segmented, Spinner } from "../ui";

type Section = "schema" | "sources" | "history";

/** A name as Cypher takes it: as it is when plain, in backticks otherwise (`khonsu_core::schema::quote_ident`). */
export function quoteIdent(name: string): string {
  return /^[A-Za-z_][A-Za-z0-9_]*$/.test(name) ? name : `\`${name.replace(/`/g, "``")}\``;
}

export function sampleForLabel(label: string): string {
  return `MATCH (n:${quoteIdent(label)})\nRETURN n\nLIMIT 100`;
}

export function sampleForType(relType: string, patterns: [string, string][]): string {
  const first = patterns[0];
  const [a, b] = first ? [`a:${quoteIdent(first[0])}`, `b:${quoteIdent(first[1])}`] : ["a", "b"];
  return `MATCH (${a})-[r:${quoteIdent(relType)}]->(${b})\nRETURN a, r, b\nLIMIT 100`;
}

/** A sample in the ontology's words: `concept` stands for every label of the graph that holds it. */
export function sampleForConcept(concept: string): string {
  return `MATCH (n:${quoteIdent(concept)})\nRETURN n\nLIMIT 100`;
}

export function sampleForTable(table: string): string {
  return `SELECT *\nFROM ${table}\nLIMIT 100`;
}

/** What is expanded, by `l:<label>`, `r:<type>`, `c:<concept>` or `t:<table>`. */
const expanded = signal<ReadonlySet<string>>(new Set());

function toggle(key: string) {
  expanded.update((now) => {
    const next = new Set(now);
    if (!next.delete(key)) next.add(key);
    return next;
  });
}

function Header(props: { title: string }) {
  return (
    <View class="flex-row px-3 pb-1 pt-3">
      <Text class="text-xs font-semibold text-muted-foreground">{props.title}</Text>
    </View>
  );
}

/** A property, column or pattern under an expanded row. */
function Detail(props: { text: string }) {
  return (
    <Text class="py-0.5 pr-3 font-mono text-xs text-muted-foreground" style={{ paddingLeft: 44 }}>
      {props.text}
    </Text>
  );
}

/**
 * A schema row: pressing it shows or hides what is under it. Its sample-query button shows only while the
 * row is hovered, so at rest the list reads as names and counts.
 */
function SchemaRow(props: {
  id: string;
  open?: boolean;
  /** Before the name: a table's icon in place of the chevron. */
  icon?: string;
  /** The label's color, as a dot. */
  dot?: string;
  name: string;
  /** What the ontology says it is: the concepts of a label, the relationships of a type. */
  means?: string;
  count?: number;
  onToggle: () => void;
  onSample: () => void;
  sampleLabel?: string;
}) {
  const hovered = signal(false);
  return (
    <View class="flex-row items-center pr-2 hover:bg-secondary" onMouseEnter={() => hovered.set(true)} onMouseLeave={() => hovered.set(false)}>
      <BaseButton
        onPress={props.onToggle}
        testID={props.id}
        accessibilityLabel={props.name}
        class="min-w-0 flex-1 flex-row items-center gap-2 py-1 pl-3 pr-1 focus-visible:ring-2 ring-ring"
      >
        <Icon name={props.icon ?? (props.open ? ChevronDown : ChevronRight)} size={12} tone="muted-foreground" />
        <If when={props.dot}>{(color) => <View class="size-2.5 flex-none rounded-full" style={{ backgroundColor: color() }} />}</If>
        <Text class="min-w-0 flex-1 text-sm text-foreground line-clamp-1">{props.name}</Text>
        <If when={props.means}>
          <Text class="min-w-0 flex-shrink text-xs text-muted-foreground line-clamp-1" testID={`${props.id}-means`}>
            {props.means}
          </Text>
        </If>
        <If when={props.count !== undefined}>
          <Text class="text-xs text-muted-foreground tabular-nums">{String(props.count)}</Text>
        </If>
      </BaseButton>
      <View style={{ opacity: hovered() ? 1 : 0 }}>
        <IconButton icon={Play} size="sm" label={props.sampleLabel ?? tr("sidebar.sample_query")} onPress={props.onSample} testID={`${props.id}-run`} />
      </View>
    </View>
  );
}

function run(language: Language, text: string, semantic = false) {
  insertQuery(language, text, true, semantic);
}

/** The concepts the open graph holds, each opening to the labels that hold it: a query by one reads them all. */
function ConceptsSection() {
  const counts = () => new Map((schema()?.labels ?? []).map((label) => [label.name, label.count]));
  return (
    <If when={(ontology()?.concepts.length ?? 0) > 0}>
      <Header title={tr("sidebar.concepts")} />
      <Each of={ontology()?.concepts ?? []} key={(concept) => concept.name}>
        {(concept) => (
          <>
            <SchemaRow
              id={`concept-${concept().name}`}
              open={expanded().has(`c:${concept().name}`)}
              icon={Shapes}
              name={concept().name}
              means={concept().holds.join(", ")}
              onToggle={() => toggle(`c:${concept().name}`)}
              onSample={() => run("cypher", sampleForConcept(concept().name), true)}
              sampleLabel={tr("sidebar.concept_query")}
            />
            <If when={expanded().has(`c:${concept().name}`)}>
              <If when={concept().description}>
                <Text class="py-0.5 pr-3 text-xs text-muted-foreground" style={{ paddingLeft: 44 }}>
                  {concept().description}
                </Text>
              </If>
              <Each of={concept().holds}>{(label) => <Detail text={`${label()}  ${counts().get(label()) ?? ""}`} />}</Each>
            </If>
          </>
        )}
      </Each>
    </If>
  );
}

function SchemaSection() {
  return (
    <If
      when={schema()}
      else={
        <View class="p-3">
          <Text class="text-sm text-muted-foreground" testID="schema-pending">
            {schemaError() ?? tr("sidebar.loading")}
          </Text>
        </View>
      }
    >
      {(s) => (
        <View class="pb-3" testID="schema">
          <Header title={tr("sidebar.labels")} />
          <If when={s().labels.length === 0}>
            <Text class="px-3 text-sm text-muted-foreground">{tr("sidebar.schema.empty")}</Text>
          </If>
          <Each of={s().labels} key={(label) => label.name}>
            {(label) => (
              <>
                <SchemaRow
                  id={`label-${label().name}`}
                  open={expanded().has(`l:${label().name}`)}
                  dot={labelColor(label().name)}
                  name={label().name}
                  means={ontology()?.labels[label().name]?.join(", ")}
                  count={label().count}
                  onToggle={() => toggle(`l:${label().name}`)}
                  onSample={() => run("cypher", sampleForLabel(label().name))}
                />
                <If when={expanded().has(`l:${label().name}`)}>
                  <Each of={label().properties}>{(p) => <Detail text={p()} />}</Each>
                </If>
              </>
            )}
          </Each>

          <Header title={tr("sidebar.relationship_types")} />
          <If when={s().relationship_types.length === 0}>
            <Text class="px-3 text-sm text-muted-foreground">—</Text>
          </If>
          <Each of={s().relationship_types} key={(rel) => rel.name}>
            {(rel) => (
              <>
                <SchemaRow
                  id={`rel-${rel().name}`}
                  open={expanded().has(`r:${rel().name}`)}
                  name={`→ ${rel().name}`}
                  means={ontology()?.types[rel().name]?.join(", ")}
                  count={rel().count}
                  onToggle={() => toggle(`r:${rel().name}`)}
                  onSample={() => run("cypher", sampleForType(rel().name, rel().patterns))}
                />
                <If when={expanded().has(`r:${rel().name}`)}>
                  <Each of={rel().patterns}>{(p) => <Detail text={`(${p()[0]})→(${p()[1]})`} />}</Each>
                  <Each of={rel().properties}>{(p) => <Detail text={p()} />}</Each>
                </If>
              </>
            )}
          </Each>

          <ConceptsSection />

          <If when={s().tables.length > 0}>
            <Header title={tr("sidebar.tables")} />
            <Each of={s().tables} key={(table) => table.name}>
              {(table) => (
                <>
                  <SchemaRow
                    id={`table-${table().name}`}
                    icon={Inbox}
                    name={table().name}
                    onToggle={() => toggle(`t:${table().name}`)}
                    onSample={() => run("sql", sampleForTable(table().name))}
                  />
                  <If when={expanded().has(`t:${table().name}`)}>
                    <Each of={table().columns}>{(c) => <Detail text={c()} />}</Each>
                  </If>
                </>
              )}
            </Each>
          </If>
        </View>
      )}
    </If>
  );
}

/** How a source's last sync went, in a line. */
function lastLine(source: Source): string {
  const last = source.last_sync as LastSync | null | undefined;
  if (!last) return tr("sources.never");
  const runs = (source.runs as { status?: string }[] | undefined) ?? [];
  if (runs[runs.length - 1]?.status === "partial") return trf("sources.last_partial", timeAgo(last.at), last.message);
  if (last.ok) return trf("sources.last_ok", timeAgo(last.at), last.nodes, last.edges);
  return trf("sources.last_failed", timeAgo(last.at), last.message);
}

/** Whether the sync the status bar names is this source's: its name alone, or followed by the plugin's progress. */
function isSyncing(source: Source): boolean {
  const label = syncing();
  return label !== null && (label === source.name || label.startsWith(`${source.name} — `) || label === source.id);
}

function SourceCard(props: { source: Source }) {
  const s = () => props.source;
  const busy = () => syncing() !== null;
  const failed = () => (s().last_sync as LastSync | null | undefined)?.ok === false;
  return (
    <View class="gap-1 rounded-md border border-border p-2" testID={`source-${s().name}`}>
      <View class="flex-row items-center gap-1">
        <Text class="min-w-0 flex-1 text-sm font-semibold text-foreground line-clamp-1">{s().name}</Text>
        <View class="rounded-sm bg-secondary px-1.5">
          <Text class="text-xs text-secondary-foreground">{s().plugin}</Text>
        </View>
      </View>
      <If when={!readOnly()}>
        <View class="flex-row items-center justify-end">
          <If
            when={!isSyncing(s())}
            else={
              <View class="h-7 w-7 items-center justify-center" testID={`source-syncing-${s().name}`}>
                <Spinner />
              </View>
            }
          >
            <IconButton icon={RotateCw} size="sm" label={tr("sources.sync")} disabled={busy()} onPress={() => syncSource(s())} testID={`source-sync-${s().name}`} />
          </If>
          <If when={s().cursor != null}>
            <IconButton icon={Download} size="sm" label={tr("sources.full_sync")} disabled={busy()} onPress={() => fullSyncSource(s())} testID={`source-full-sync-${s().name}`} />
          </If>
          <IconButton icon={Pencil} size="sm" label={tr("sources.edit")} disabled={busy()} onPress={() => openEditSource(s())} testID={`source-edit-${s().name}`} />
          <IconButton icon={Trash2} size="sm" label={tr("sources.remove")} disabled={busy()} onPress={() => removeSource(s())} testID={`source-remove-${s().name}`} />
        </View>
      </If>
      <Text class={`text-xs ${failed() ? "text-destructive" : "text-muted-foreground"}`} testID={`source-last-${s().name}`}>
        {lastLine(s())}
      </Text>
    </View>
  );
}

function SourcesSection() {
  return (
    <View class="gap-2 p-2" testID="sources-list">
      <If when={sources().length === 0}>
        <Text class="px-1 text-sm text-muted-foreground">{tr("sources.empty")}</Text>
      </If>
      <Each of={sources()} key={(source) => source.id}>
        {(source) => <SourceCard source={source()} />}
      </Each>
    </View>
  );
}

/** Forgets the open graph's history; other graphs keep theirs. */
async function clearHistory() {
  try {
    await call("sources.clearHistory");
  } catch (error) {
    console.warn("the history was not cleared:", error);
  }
  void reloadLists();
}

function HistoryRow(props: { entry: HistoryEntry; index: number }) {
  const e = () => props.entry;
  return (
    <BaseButton
      onPress={() => insertQuery(e().language, e().text, false)}
      testID={`history-${props.index}`}
      accessibilityLabel={e().text}
      class={`gap-0.5 border-l-2 px-3 py-1 hover:bg-secondary focus-visible:ring-2 ring-ring ${e().ok ? "border-transparent" : "border-destructive"}`}
    >
      <Text class="font-mono text-xs text-foreground line-clamp-1">{e().text.split("\n")[0] ?? ""}</Text>
      <Text class="text-xs text-muted-foreground">{`${e().language === "cypher" ? "Cypher" : "SQL"} · ${timeAgo(e().at)}`}</Text>
    </BaseButton>
  );
}

function HistorySection() {
  const shown = () => history().slice(0, 200).map((entry, index) => ({ entry, index }));
  return (
    <View class="py-1" testID="history-list">
      <If
        when={history().length > 0}
        else={
          <View class="p-3">
            <Text class="text-sm text-muted-foreground">{tr("sidebar.history.empty")}</Text>
          </View>
        }
      >
        <View class="flex-row justify-end px-3 py-1">
          <Button variant="ghost" size="sm" label={tr("sidebar.history.clear")} onPress={() => void clearHistory()} testID="clear-history" />
        </View>
        <Each of={shown()}>{(row) => <HistoryRow entry={row().entry} index={row().index} />}</Each>
      </If>
    </View>
  );
}

export function Sidebar(): JSX.Element {
  const section = signal<Section>("schema");
  // Another graph's labels and types are not this one's: nothing of it stays expanded.
  cleanup(onGraphChanged(() => expanded.set(new Set())));
  const hasGraph = () => graph() !== null;

  return (
    <View class="flex-1 border-r border-border bg-sidebar" testID="sidebar">
      <View class="flex-row items-center gap-1 px-2 pt-2">
        <Segmented
          class="flex-1"
          label={tr("sidebar.tab.schema")}
          value={section()}
          onChange={section.set}
          testID="sidebar-tab"
          options={[
            { value: "schema", label: tr("sidebar.tab.schema") },
            { value: "sources", label: tr("sidebar.tab.sources") },
            { value: "history", label: tr("sidebar.tab.history") },
          ]}
        />
        <If when={hasGraph() && section() === "schema"}>
          <IconButton icon={RotateCw} size="sm" label={tr("sidebar.refresh_schema")} onPress={() => void reloadSchema()} testID="refresh-schema" />
        </If>
        {/* The Sources tab's one action sits where Schema keeps its refresh, rather than on a row of its own. */}
        <If when={hasGraph() && section() === "sources" && !readOnly()}>
          <IconButton icon={Plus} size="sm" label={tr("sources.add")} onPress={openAddSource} testID="add-source" />
        </If>
      </View>
      <Scroll class="min-h-0 flex-1" testID="sidebar-body">
        <If
          when={hasGraph()}
          else={
            <View class="p-3">
              <Text class="text-sm text-muted-foreground">{tr("sidebar.no_graph")}</Text>
            </View>
          }
        >
          <If when={section() === "schema"}>
            <SchemaSection />
          </If>
          <If when={section() === "sources"}>
            <SourcesSection />
          </If>
          <If when={section() === "history"}>
            <HistorySection />
          </If>
        </If>
      </Scroll>
    </View>
  );
}
