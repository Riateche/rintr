// Serves the demo page for local development: the files in `web/`, plus the wasm module
// straight from cargo's target directory.
//
//     cargo build -p rintr-wasm --target wasm32-wasip1 --release
//     mise exec -- node wasm/serve.mjs [port]

import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const WEB_DIR = fileURLToPath(new URL("./web/", import.meta.url));
const WASM_NAME = "rintr_wasm.wasm";
const WASM_PATH = fileURLToPath(
  new URL(`../target/wasm32-wasip1/release/${WASM_NAME}`, import.meta.url),
);
const CONTENT_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".wasm": "application/wasm",
};
const port = Number(process.argv[2] ?? 8100);

const server = http.createServer((request, response) => {
  const urlPath = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
  const name = urlPath === "/" ? "index.html" : urlPath.slice(1);
  // Only the files directly in `web/`: nothing with a directory in it gets through.
  const filePath = name === WASM_NAME ? WASM_PATH : path.join(WEB_DIR, path.basename(name));
  const contentType = CONTENT_TYPES[path.extname(filePath)];
  if (name !== path.basename(name) || !contentType || !fs.existsSync(filePath)) {
    response.writeHead(404, { "Content-Type": "text/plain" }).end("not found\n");
    return;
  }
  response.writeHead(200, { "Content-Type": contentType, "Cache-Control": "no-cache" });
  fs.createReadStream(filePath).pipe(response);
});

server.listen(port, "127.0.0.1", () => {
  console.log(`http://localhost:${port}/`);
});
