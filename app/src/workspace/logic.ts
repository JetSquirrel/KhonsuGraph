/** What the workspace decides from a query's text alone: nothing here touches the window or the graph. */
import type { Language } from "../types";

/** What a new tab of `language` starts with when nothing else is asked for. */
export function defaultText(language: Language): string {
  return language === "sql" ? "SELECT *\nFROM information_schema.tables\nLIMIT 100" : "MATCH (n)-[r]->(m)\nRETURN n, r, m\nLIMIT 100";
}

/** Whether a query tab holds anything beyond what a new tab starts with. */
export function isWork(language: Language, text: string): boolean {
  const trimmed = text.trim();
  return trimmed !== "" && trimmed !== defaultText(language).trim();
}

/** Statements that may change labels, types or tables: the sidebar reloads after them. */
const WRITE_WORDS = new Set(["CREATE", "MERGE", "DELETE", "SET", "INSERT", "DROP", "ALTER", "UPDATE", "REMOVE"]);

/** Whether `text` holds a word that writes, as a whole word. */
export function changesSchema(text: string): boolean {
  return text
    .toUpperCase()
    .split(/[^A-Z0-9_]/)
    .some((word) => WRITE_WORDS.has(word));
}

/** Whether a result is `EXPLAIN`'s plan, which HawDB answers as rows of one `plan` column. */
export function isPlan(columns: string[], text: string): boolean {
  return columns.length === 1 && columns[0] === "plan" && text.trimStart().toUpperCase().startsWith("EXPLAIN");
}
