// Smoke test of the wasm module, through the same glue code as the web page uses.
//
//     cargo build -p rintr-wasm --target wasm32-wasip1 --release
//     mise exec -- node wasm/test.mjs

import assert from "node:assert/strict";
import fs from "node:fs";
import { Rintr } from "./web/rintr.js";

const wasmPath =
  process.argv[2] ??
  new URL("../target/wasm32-wasip1/release/rintr_wasm.wasm", import.meta.url);

const output = { 1: "", 2: "" };
const rintr = new Rintr(new WebAssembly.Module(fs.readFileSync(wasmPath)), (fd, text) => {
  output[fd] += text;
});

function run(code) {
  output[1] = "";
  output[2] = "";
  const ok = rintr.run(code);
  return { ok, stdout: output[1], stderr: output[2] };
}

let start = performance.now();
assert.ok(rintr.init(), `init failed: ${output[2]}`);
console.log(`init: ${Math.round(performance.now() - start)} ms`);

start = performance.now();
let result = run(`
extern crate alloc;
use alloc::vec::Vec;

fn fib(n: u32) -> u32 {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn main() {
    let mut v: Vec<u32> = Vec::new();
    for i in 0..10 {
        v.push(fib(i));
    }
    println!("{:?}", v);
}
`);
console.log(`run: ${Math.round(performance.now() - start)} ms`);
assert.deepEqual(result, {
  ok: true,
  stdout: "[0, 1, 1, 2, 3, 5, 8, 13, 21, 34]\n",
  stderr: "",
});

// A second program replaces the first one; a failing one reports to stderr.
result = run(`fn main() { let x: u32 = "no"; }`);
assert.equal(result.ok, false);
assert.equal(result.stdout, "");
assert.match(result.stderr, /mismatched types|expected/);

// Unbounded recursion must be stopped by the interpreter, not by the engine's stack.
result = run(`
fn f(n: u64) -> u64 { f(n + 1) + 1 }
fn main() { println!("{}", f(0)); }
`);
assert.equal(result.ok, false);
assert.notEqual(result.stderr, "");
console.log(`recursion error: ${result.stderr.trim().split("\n")[0]}`);

// The interpreter is still usable after an error.
result = run(`fn main() { println!("still here"); }`);
assert.deepEqual(result, { ok: true, stdout: "still here\n", stderr: "" });

console.log("ok");
