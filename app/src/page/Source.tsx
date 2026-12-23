/**
 * A page's source view: the file's text in an editor, coloured as JSON, with what is wrong with it as
 * a page marked as it is typed. Edits are written back with the save button or ⌘S.
 *
 * The editor is never reset under the person's hands: a re-read replaces its text only while it holds
 * no unsaved edits. A file that cannot be read shows its error here rather than replacing the tab.
 */
import { computed, Text, View, type JSX } from "nsh";
import { Editor, type EditorDiagnostic } from "nsh/base";
import { CircleX } from "nsh-icon-lucide";
import { tr } from "../i18n";
import { callSync } from "../native";
import { Icon, Spinner } from "../ui";
import type { PageStore } from "./store";

interface Problem {
  line: number;
  column: number;
  endLine: number;
  endColumn: number;
  message: string;
}

/** What is wrong with `text` as a page, for the editor to mark. */
export function diagnose(text: string): EditorDiagnostic[] {
  try {
    return callSync<Problem[]>("page.diagnose", { text }).map((p) => ({
      range: { start: { line: p.line, column: p.column }, end: { line: p.endLine, column: p.endColumn } },
      severity: "error",
      message: p.message,
      source: "page",
    }));
  } catch {
    return [];
  }
}

/** The query editor's look. */
const EDITOR_CLASSES = {
  content: "text-editor-foreground",
  lineNumber: "text-editor-line-number",
  activeLineNumber: "text-editor-foreground",
  activeLine: "bg-editor-active-line",
  selection: "bg-selection/60",
};

export function SourceView(props: { store: PageStore; active: boolean }): JSX.Element {
  const store = props.store;
  const diagnostics = computed(() => diagnose(store.buffer()));
  const read = () => store.source();
  const failure = () => {
    const source = read();
    return source !== null && "error" in source ? source.error : null;
  };
  return (
    <View class="flex-1 min-h-0">
      <If
        when={read() !== null}
        else={
          <View class="flex-1 items-center justify-center gap-2">
            <Spinner size={20} />
            <Text class="text-sm text-muted-foreground">{tr("results.running")}</Text>
          </View>
        }
      >
        <If
          when={failure()}
          else={
            <Editor
              value={store.buffer()}
              onChange={(e) => store.buffer.set(e.value)}
              language="json"
              diagnostics={diagnostics()}
              lineNumbers
              tabSize={2}
              hardTabs={false}
              classes={EDITOR_CLASSES}
              accessibilityLabel={tr("page.source.tooltip")}
              testID={props.active ? "page-source-editor" : undefined}
              class="flex-1 bg-background"
            />
          }
        >
          {(message) => (
            <View class="p-3">
              <View class="flex-row gap-2 rounded-(--radius) border border-destructive/40 bg-destructive/10 p-3" testID="page-source-error">
                <Icon name={CircleX} size={16} tone="destructive" />
                <View class="flex-1 gap-1">
                  <Text class="text-sm font-medium text-foreground">{tr("page.spec_failed")}</Text>
                  <Text class="text-xs text-destructive">
                    {message()}
                  </Text>
                </View>
              </View>
            </View>
          )}
        </If>
      </If>
    </View>
  );
}
