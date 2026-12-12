// Runs the interpreter off the main thread: both loading `core` and running a program
// can block for a long time.
//
// Messages in:  { type: "init", module }   the compiled wasm module
//               { type: "run", code }
// Messages out: { type: "ready" }
//               { type: "output", fd, text }
//               { type: "done", ok, ms }
//               { type: "crashed", message }  the instance is unusable; start a new worker

import { Rintr } from "./rintr.js";

let rintr;

function output(fd, text) {
  postMessage({ type: "output", fd, text });
}

onmessage = ({ data }) => {
  try {
    if (data.type === "init") {
      rintr = new Rintr(data.module, output);
      if (!rintr.init()) {
        throw new Error("failed to load the standard library");
      }
      postMessage({ type: "ready" });
    } else if (data.type === "run") {
      const start = performance.now();
      const ok = rintr.run(data.code);
      postMessage({ type: "done", ok, ms: performance.now() - start });
    }
  } catch (error) {
    // A trap: a panic in the interpreter, or the engine's stack or memory running out.
    // Whatever the instance was in the middle of is left half done.
    postMessage({ type: "crashed", message: String(error?.message ?? error) });
  }
};
