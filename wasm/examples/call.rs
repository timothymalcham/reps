//! Answers one request from standard input on standard output, natively:
//!
//! ```text
//! echo '{"op":"card_new","now":0}' | cargo run --example call
//! ```
//!
//! Useful for trying the interface out, and for running a binding's tests
//! on a machine that cannot build WebAssembly.

use std::io::Read;

fn main() {
    let mut request = String::new();
    std::io::stdin()
        .read_to_string(&mut request)
        .expect("a UTF-8 request on standard input");
    println!("{}", reps_wasm::call(&request));
}
