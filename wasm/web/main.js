const EXAMPLES = {
  "Hello, world": `fn main() {
    println!("Hello, world!");
}
`,
  Fibonacci: `extern crate alloc;

use alloc::vec::Vec;

fn fib(n: u32) -> u64 {
    if n < 2 {
        n as u64
    } else {
        fib(n - 1) + fib(n - 2)
    }
}

fn main() {
    const COUNT: u32 = 15;
    let mut numbers: Vec<u64> = Vec::new();
    for i in 0..COUNT {
        numbers.push(fib(i));
    }
    println!("First {COUNT} Fibonacci numbers:");
    println!("{:?}", numbers);
}
`,
  "Traits and generics": `trait Shape {
    fn area(&self) -> f64;
    fn name(&self) -> &'static str;
}

struct Circle {
    radius: f64,
}

struct Rect {
    width: f64,
    height: f64,
}

impl Shape for Circle {
    fn area(&self) -> f64 {
        3.14159 * self.radius * self.radius
    }
    fn name(&self) -> &'static str {
        "circle"
    }
}

impl Shape for Rect {
    fn area(&self) -> f64 {
        self.width * self.height
    }
    fn name(&self) -> &'static str {
        "rectangle"
    }
}

fn describe<T: Shape>(shape: &T) {
    println!("{} with area {}", shape.name(), shape.area());
}

fn main() {
    describe(&Circle { radius: 2.0 });
    describe(&Rect { width: 3.0, height: 4.5 });
}
`,
  "Borrow checker error": `extern crate alloc;

use alloc::string::String;

fn main() {
    let text = String::from("moved");
    let other = &text;
    println!("{}", text);
    drop(text);
    println!("{}", other);
}
`,
};

const codeElement = document.getElementById("code");
const outputElement = document.getElementById("output");
const statusElement = document.getElementById("status");
const runButton = document.getElementById("run");
const stopButton = document.getElementById("stop");
const exampleSelect = document.getElementById("example");

/** The compiled module: kept so that a replacement worker does not download it again. */
let module;
let worker;
/** "loading" | "ready" | "running" */
let state = "loading";

function setState(newState, status) {
  state = newState;
  runButton.disabled = state !== "ready";
  stopButton.disabled = state !== "running";
  statusElement.textContent = status;
}

function appendOutput(text, className) {
  const span = document.createElement("span");
  span.className = className;
  span.textContent = text;
  outputElement.append(span);
  outputElement.scrollTop = outputElement.scrollHeight;
}

function formatMs(ms) {
  return ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`;
}

/** Start a worker and have it load the standard library. */
function startWorker() {
  const loadStart = performance.now();
  setState("loading", "Loading the standard library…");
  worker = new Worker("worker.js", { type: "module" });
  worker.onmessage = ({ data }) => {
    if (data.type === "ready") {
      setState("ready", `Ready (standard library loaded in ${formatMs(performance.now() - loadStart)}).`);
    } else if (data.type === "output") {
      appendOutput(data.text, data.fd === 2 ? "stderr" : "stdout");
    } else if (data.type === "done") {
      setState("ready", `${data.ok ? "Finished" : "Failed"} in ${formatMs(data.ms)}.`);
    } else if (data.type === "crashed") {
      appendOutput(`\nThe interpreter crashed: ${data.message}\n`, "stderr");
      restartWorker();
    }
  };
  worker.onerror = (event) => {
    appendOutput(`\nThe interpreter crashed: ${event.message}\n`, "stderr");
    restartWorker();
  };
  worker.postMessage({ type: "init", module });
}

/** The only way to interrupt a running program, and to recover from a trap. */
function restartWorker() {
  worker.terminate();
  startWorker();
}

function run() {
  if (state !== "ready") {
    return;
  }
  outputElement.textContent = "";
  setState("running", "Running…");
  worker.postMessage({ type: "run", code: codeElement.value });
}

runButton.addEventListener("click", run);
stopButton.addEventListener("click", () => {
  appendOutput("\nStopped.\n", "stderr");
  restartWorker();
});

for (const name of Object.keys(EXAMPLES)) {
  exampleSelect.append(new Option(name));
}
exampleSelect.addEventListener("change", () => {
  codeElement.value = EXAMPLES[exampleSelect.value];
});
exampleSelect.value = "Fibonacci";
codeElement.value = EXAMPLES.Fibonacci;

codeElement.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
    event.preventDefault();
    run();
  } else if (event.key === "Tab" && !event.shiftKey && !event.altKey) {
    // Indent instead of leaving the editor. Escape then Tab still moves the focus on.
    event.preventDefault();
    codeElement.setRangeText("    ", codeElement.selectionStart, codeElement.selectionEnd, "end");
  }
});

try {
  module = await WebAssembly.compileStreaming(fetch("rintr_wasm.wasm"));
  startWorker();
} catch (error) {
  setState("loading", `Failed to load the interpreter: ${error.message}`);
}
