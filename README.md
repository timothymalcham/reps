# reps

A spaced repetition engine to drop into flashcard and learning apps. It
decides when something should next be practised; your app keeps the content
and the storage.

The engine is meant to be used from several languages and to behave
identically in all of them. Rust is the first, and JavaScript and
TypeScript use the same Rust code compiled to WebAssembly.

| Path | What it is |
| --- | --- |
| [`rust/`](rust) | The Rust crate, and the implementation that defines the engine's behaviour |
| [`js/`](js) | The JavaScript and TypeScript package: the Rust engine as WebAssembly, with a typed API |
| [`wasm/`](wasm) | The engine as a WebAssembly module with a JSON interface, which `js/` wraps and other languages can bind to |
| [`vectors/`](vectors) | Conformance vectors every implementation must pass, with the rules written out for porters |
| [`deep-research-report.md`](deep-research-report.md) | The research behind the design |

## What it does

- **Memory model:** FSRS-6, which tracks a difficulty and a stability per
  item and predicts the probability of recall at any moment. The model sits
  behind an interface and can be replaced.
- **Scheduling:** the next review falls due when predicted recall decays to
  a target you choose, per app or per item, using the time that actually
  passed rather than the time that was planned.
- **Study queue:** what to study now and in what order, with daily limits
  and pacing for new items.
- **Planning:** a forecast of the reviews the coming days hold, and an
  estimate of what each retention target costs and delivers.
- **Fitting and evaluation:** fit the model's parameters to a learner's
  history, and measure how well its predictions are calibrated.

See [`rust/README.md`](rust/README.md) for the API and examples, and
[`js/README.md`](js/README.md) for the JavaScript package.

## Adding a language

There are two ways. A language that can load WebAssembly can bind to the
module in [`wasm/`](wasm), as the JavaScript package does: the engine is
then the same code, and the binding only has to pass JSON across.
[`wasm/README.md`](wasm/README.md) lists the operations.

The other way is a port. Read [`vectors/README.md`](vectors/README.md). It specifies the vector
formats and every rule that is not in the FSRS-6 reference: interval fuzz,
day boundaries, the study queue, the forecast, manual operations, grading,
calibration, the retention trade-off and the stored data format. An
implementation is conformant when it passes every file in `vectors/`, and a
binding should run them too: the JavaScript package does.

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.
