// Loading the WebAssembly engine and sending it requests. Everything else
// in the package goes through `request`.

/** Thrown when the engine refuses a request, or is used before `init`. */
export class RepsError extends Error {
  override name = "RepsError";
}

/** Answers one JSON request with one JSON response. */
export type Engine = (request: string) => string;

let engine: Engine | undefined;
let loading: Promise<void> | undefined;

/**
 * Loads the engine. Await this once before anything else; later calls do
 * nothing.
 *
 * With no argument it uses the WebAssembly module built into the package,
 * which works in Node, Deno, Bun and browsers. A host that does not allow
 * compiling WebAssembly at run time (Cloudflare Workers, for one) must be
 * given the module instead: import `reps-engine/reps.wasm` the way that
 * host provides, and pass it here.
 */
export function init(module?: WebAssembly.Module | BufferSource): Promise<void> {
  if (engine) return Promise.resolve();
  loading ??= load(module).catch((error: unknown) => {
    loading = undefined;
    throw error;
  });
  return loading;
}

async function load(source?: WebAssembly.Module | BufferSource): Promise<void> {
  const module =
    source instanceof WebAssembly.Module
      ? source
      : await WebAssembly.compile(source ?? (await embedded()));
  const instance = await WebAssembly.instantiate(module, {});
  engine ??= bind(instance.exports as unknown as Exports);
}

async function embedded(): Promise<Uint8Array<ArrayBuffer>> {
  const { base64 } = await import("./generated/wasm.ts");
  return Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
}

/** What the module exports; `wasm/src/abi.rs` documents the protocol. */
interface Exports {
  memory: WebAssembly.Memory;
  reps_alloc(len: number): number;
  reps_call(pointer: number, len: number): number;
  reps_response(): number;
}

function bind(exports: Exports): Engine {
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  // The memory can grow during a call, which replaces its buffer, so the
  // buffer is looked up afresh each time it is used.
  const bytes = (pointer: number, len: number) =>
    new Uint8Array(exports.memory.buffer, pointer >>> 0, len >>> 0);
  return (request) => {
    const encoded = encoder.encode(request);
    const pointer = exports.reps_alloc(encoded.length);
    bytes(pointer, encoded.length).set(encoded);
    const len = exports.reps_call(pointer, encoded.length);
    return decoder.decode(bytes(exports.reps_response(), len));
  };
}

/**
 * Replaces the engine. For tests on a machine that cannot build
 * WebAssembly; not part of the package's interface.
 */
export function useEngine(replacement: Engine): void {
  engine = replacement;
}

/** Sends one operation to the engine and returns its result. */
export function request<T>(op: string, args: object = {}): T {
  if (!engine) {
    throw new RepsError("the engine is not loaded: await init() first");
  }
  const text = JSON.stringify({ ...args, op });
  let response: { ok: T } | { error: string };
  try {
    response = JSON.parse(engine(text));
  } catch (cause) {
    throw new RepsError(`the engine failed on a ${op} request`, { cause });
  }
  if ("error" in response) {
    throw new RepsError(`${op}: ${response.error}`);
  }
  return response.ok;
}
