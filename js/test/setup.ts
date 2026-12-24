// Loads the engine for the tests.
//
// Normally that is the WebAssembly module built into the package. On a
// machine that cannot build WebAssembly, set REPS_NATIVE_ENGINE to the
// `call` example built from ../wasm (`cargo build --release --example
// call`) and the tests run the same requests through that instead. Only
// the few lines that pass bytes to WebAssembly then go untested.

import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";

import { useEngine } from "../src/engine.ts";
import { init } from "../src/index.ts";

const native = process.env.REPS_NATIVE_ENGINE;
if (native) {
  useEngine((request) => {
    const result = spawnSync(native, { input: request, encoding: "utf8", maxBuffer: 1 << 28 });
    if (result.status !== 0) {
      throw new Error(`${native} failed: ${result.error ?? result.stderr}`);
    }
    return result.stdout;
  });
} else {
  await init();
}

/** A file from the shared conformance vectors. */
export function vectors(file: string): any {
  const url = new URL(`../../vectors/${file}`, import.meta.url);
  const document = JSON.parse(readFileSync(url, "utf8"));
  if (document.format !== 1) throw new Error(`${file}: unknown format`);
  return document;
}

/**
 * Whether a value matches a vector's expectation. Whole numbers are
 * compared exactly and other numbers within the vectors' tolerance.
 */
export function matches(expected: unknown, actual: unknown): boolean {
  if (typeof expected === "number" && typeof actual === "number") {
    if (Number.isInteger(expected) && Number.isInteger(actual)) return expected === actual;
    return Math.abs(expected - actual) <= 1e-9 * Math.max(Math.abs(expected), 1);
  }
  return expected === actual;
}

/** Checks a value against an expectation, through arrays and objects. */
export function assertMatches(expected: unknown, actual: unknown, context: string): void {
  if (Array.isArray(expected) && Array.isArray(actual)) {
    if (expected.length !== actual.length) throw new Error(`${context}: length`);
    expected.forEach((e, i) => assertMatches(e, actual[i], `${context}[${i}]`));
  } else if (isObject(expected) && isObject(actual)) {
    if (Object.keys(expected).length !== Object.keys(actual).length) {
      throw new Error(`${context}: fields`);
    }
    for (const [field, e] of Object.entries(expected)) {
      assertMatches(e, actual[field], `${context}.${field}`);
    }
  } else if (!matches(expected, actual)) {
    throw new Error(
      `${context}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`,
    );
  }
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
