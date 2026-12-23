/**
 * Colors for a query's text, in the theme's `syntax-*` tokens. Cypher and SQL share most of their words,
 * so one scan serves both: comments, strings, numbers, keywords, functions, and for Cypher the labels and
 * types after a colon and `$parameters`.
 */
import type { EditorDecoration } from "nsh/base";
import type { Language } from "../types";

const WORDS =
  "ALL ALTER AND ANY AS ASC ASCENDING BETWEEN BY CALL CASE CONSTRAINT CONTAINS CREATE CROSS DELETE DESC DESCENDING DETACH DISTINCT DROP ELSE END ENDS EXISTS EXPLAIN FOREACH FROM FULL GROUP HAVING IN INDEX INNER INSERT INTO IS JOIN LEFT LIKE LIMIT MATCH MERGE NOT ON OPTIONAL OR ORDER OUTER PROFILE REMOVE RETURN RIGHT SELECT SET SKIP STARTS TABLE THEN UNION UNIQUE UNWIND UPDATE USING VALUES VIEW WHEN WHERE WITH XOR YIELD OFFSET PRIMARY KEY DEFAULT";
const KEYWORDS = new Set(WORDS.split(" "));
const CONSTANTS = new Set(["TRUE", "FALSE", "NULL"]);

const CLASS = {
  comment: "text-syntax-comment italic",
  string: "text-syntax-string",
  number: "text-syntax-number",
  keyword: "text-syntax-keyword",
  function: "text-syntax-function",
  type: "text-syntax-type",
  special: "text-syntax-special",
} as const;

const isWordStart = (c: string) => /[A-Za-z_]/.test(c);
const isWord = (c: string) => /[A-Za-z0-9_]/.test(c);
const isDigit = (c: string) => c >= "0" && c <= "9";

/** The decorations that color `text` as a query in `language`. */
export function highlight(text: string, language: Language): EditorDecoration[] {
  const out: EditorDecoration[] = [];
  let line = 0;
  let lineStart = 0;
  const n = text.length;
  // A token may span lines (a block comment, a string): one decoration per line it covers.
  const mark = (start: number, end: number, kind: keyof typeof CLASS) => {
    let from = start;
    for (let i = start; i <= end; i++) {
      if (i === end || text[i] === "\n") {
        if (i > from) out.push({ range: { start: { line, column: from - lineStart }, end: { line, column: i - lineStart } }, class: CLASS[kind] });
        if (i < end) {
          line++;
          lineStart = i + 1;
          from = i + 1;
        }
      }
    }
  };
  let i = 0;
  while (i < n) {
    const c = text[i];
    const next = text[i + 1];
    if (c === "\n") {
      line++;
      lineStart = ++i;
    } else if ((c === "/" && next === "/") || (c === "-" && next === "-")) {
      let end = text.indexOf("\n", i);
      if (end < 0) end = n;
      mark(i, end, "comment");
      i = end;
    } else if (c === "/" && next === "*") {
      let end = text.indexOf("*/", i + 2);
      end = end < 0 ? n : end + 2;
      mark(i, end, "comment");
      i = end;
    } else if (c === "'" || c === '"' || c === "`") {
      let end = i + 1;
      while (end < n && text[end] !== c) end += text[end] === "\\" ? 2 : 1;
      end = Math.min(n, end + 1);
      // Backticks (and SQL's double quotes) name things rather than hold text.
      mark(i, end, c === "`" || (c === '"' && language === "sql") ? "type" : "string");
      i = end;
    } else if (isDigit(c) && !(i > 0 && isWord(text[i - 1]))) {
      let end = i + 1;
      while (end < n && (isDigit(text[end]) || (text[end] === "." && isDigit(text[end + 1] ?? "")) || /[eExXa-fA-F_]/.test(text[end]))) end++;
      mark(i, end, "number");
      i = end;
    } else if (c === "$" && isWord(next ?? "")) {
      let end = i + 1;
      while (end < n && isWord(text[end])) end++;
      mark(i, end, "special");
      i = end;
    } else if (isWordStart(c)) {
      let end = i + 1;
      while (end < n && isWord(text[end])) end++;
      const word = text.slice(i, end).toUpperCase();
      let after = end;
      while (after < n && text[after] === " ") after++;
      // `(n:Label)` and `[:TYPE]` have the colon against the name; a map's `{key: value}` has a space.
      if (language === "cypher" && text[i - 1] === ":" && text[i - 2] !== ":") mark(i, end, "type");
      else if (KEYWORDS.has(word)) mark(i, end, "keyword");
      else if (CONSTANTS.has(word)) mark(i, end, "number");
      else if (text[after] === "(") mark(i, end, "function");
      i = end;
    } else {
      i++;
    }
  }
  return out;
}
