/**
 * Calls into KhonsuGraph's Rust (`ext/khonsugraph-native`): `call("graph.open", { path })`.
 *
 * A method is named `<area>.<verb>`; each area's methods are listed in its Rust file. Arguments and
 * answers are JSON. A failed call rejects with a `NativeError`, which carries a query's line and column
 * when HawDB gave them.
 */
import { Khonsu } from "khonsugraph-native";

export class NativeError extends Error {
  /** What kind of failure: `read_only`, `no_graph`, `syntax`, `locked`, … or `error` when Rust gave only words. */
  kind: string;
  line?: number;
  column?: number;
  /** Whatever else the method sent along (an open's `current` graph, `hint`, `path`). */
  detail: Record<string, unknown>;

  constructor(raw: unknown) {
    const text = raw instanceof Error ? raw.message : String(raw);
    let detail: Record<string, unknown> = {};
    try {
      const parsed = JSON.parse(text.replace(/^Error: /, ""));
      if (parsed && typeof parsed === "object") detail = parsed;
    } catch {
      // Plain words.
    }
    super(typeof detail.message === "string" ? detail.message : text.replace(/^Error: /, ""));
    this.name = "NativeError";
    this.kind = typeof detail.kind === "string" ? detail.kind : "error";
    this.line = typeof detail.line === "number" ? detail.line : undefined;
    this.column = typeof detail.column === "number" ? detail.column : undefined;
    this.detail = detail;
  }
}

/** What Rust starts a string with that stands for an integer a JavaScript number would round. */
const LARGE_INTEGER = "\u0000int:";

/** JSON from Rust as values: an integer beyond 2^53 is a `BigInt`, with every digit it has in the graph. */
function fromNative(text: string): unknown {
  // Few answers hold one, and a reviver is slow over thousands of rows.
  if (!text.includes("\\u0000int:")) return JSON.parse(text);
  return JSON.parse(text, (_key, value) => (typeof value === "string" && value.startsWith(LARGE_INTEGER) ? BigInt(value.slice(LARGE_INTEGER.length)) : value));
}

/** `JSON.stringify`, with a `BigInt` as the plain integer it is. */
export function toJson(value: unknown, indent?: number): string {
  let large = false;
  const text = JSON.stringify(
    value,
    (_key, item) => {
      if (typeof item !== "bigint") return item;
      large = true;
      return `${LARGE_INTEGER}${item}`;
    },
    indent,
  );
  return large ? text.replace(/"\\u0000int:(-?\d+)"/g, "$1") : text;
}

/** Runs `method` off the UI thread. */
export async function call<T = unknown>(method: string, args?: object): Promise<T> {
  try {
    return fromNative(await Khonsu.call(method, args ? toJson(args) : "")) as T;
  } catch (error) {
    throw error instanceof NativeError ? error : new NativeError(error);
  }
}

/** Runs `method` inside this call: only for the methods whose Rust says they are quick. */
export function callSync<T = unknown>(method: string, args?: object): T {
  try {
    return fromNative(Khonsu.callSync(method, args ? toJson(args) : "")) as T;
  } catch (error) {
    throw error instanceof NativeError ? error : new NativeError(error);
  }
}

/**
 * Asks for a file or folder that exists with the system's open dialog and resolves with its path, or `null`
 * when the person cancels. `"any"` takes either where the system's dialog can (macOS), a file elsewhere.
 * `label` names the button that confirms.
 */
export async function pickPath(kind: "file" | "folder" | "any", label = ""): Promise<string | null> {
  try {
    return (await Khonsu.pickPath(kind, label)) || null;
  } catch (error) {
    throw new NativeError(error);
  }
}

type Handler = (payload: any) => void;
const handlers = new Map<string, Set<Handler>>();
let polling: ReturnType<typeof setInterval> | undefined;

/**
 * Listens for what Rust says without being asked (`events::push(name, payload)`): a sync's progress, a
 * `khonsu` command reaching the window. Returns what stops listening.
 */
export function onNative(name: string, handler: Handler): () => void {
  let set = handlers.get(name);
  if (!set) handlers.set(name, (set = new Set()));
  set.add(handler);
  polling ??= setInterval(drain, 200);
  return () => set.delete(handler);
}

function drain() {
  let events: { name: string; payload: unknown }[];
  try {
    events = fromNative(Khonsu.poll()) as typeof events;
  } catch {
    return;
  }
  for (const event of events) {
    for (const handler of handlers.get(event.name) ?? []) {
      try {
        handler(event.payload);
      } catch (error) {
        console.error(`native event ${event.name}:`, error);
      }
    }
  }
}
