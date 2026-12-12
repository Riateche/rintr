// Loads the rintr wasm module and runs programs in it. Works in a browser worker and in Node.
//
// The module targets `wasm32-wasip1`, but uses very little of WASI: it writes to stdout and
// stderr, and the Rust standard library asks for the environment, the clock and random bytes.
// That is all this file provides.

const ERRNO_SUCCESS = 0;
const ERRNO_BADF = 8;
const FILETYPE_CHARACTER_DEVICE = 2;

/** Thrown out of the module when it calls `proc_exit`, which must not return. */
class Exit extends Error {
  constructor(code) {
    super(`exited with code ${code}`);
    this.code = code;
  }
}

export class Rintr {
  /**
   * @param {WebAssembly.Module} module the compiled `rintr_wasm.wasm`
   * @param {(fd: 1 | 2, text: string) => void} onOutput receives what programs print (fd 1)
   *   and the errors (fd 2)
   */
  constructor(module, onOutput) {
    this.onOutput = onOutput;
    this.decoders = { 1: new TextDecoder(), 2: new TextDecoder() };
    const instance = new WebAssembly.Instance(module, {
      wasi_snapshot_preview1: this.wasi(),
    });
    this.exports = instance.exports;
    this.exports._initialize?.();
  }

  view() {
    // Not cached: the buffer is replaced whenever the memory grows.
    return new DataView(this.exports.memory.buffer);
  }

  bytes(ptr, len) {
    return new Uint8Array(this.exports.memory.buffer, ptr, len);
  }

  wasi() {
    return {
      fd_write: (fd, iovs, iovsLen, nwritten) => {
        if (fd !== 1 && fd !== 2) {
          return ERRNO_BADF;
        }
        const view = this.view();
        let written = 0;
        for (let i = 0; i < iovsLen; i++) {
          const ptr = view.getUint32(iovs + i * 8, true);
          const len = view.getUint32(iovs + i * 8 + 4, true);
          // A write can end in the middle of a UTF-8 sequence, hence `stream`.
          const text = this.decoders[fd].decode(this.bytes(ptr, len), { stream: true });
          if (text !== "") {
            this.onOutput(fd, text);
          }
          written += len;
        }
        this.view().setUint32(nwritten, written, true);
        return ERRNO_SUCCESS;
      },
      fd_fdstat_get: (fd, stat) => {
        if (fd > 2) {
          return ERRNO_BADF;
        }
        this.bytes(stat, 24).fill(0);
        this.view().setUint8(stat, FILETYPE_CHARACTER_DEVICE);
        return ERRNO_SUCCESS;
      },
      environ_sizes_get: (count, bufSize) => {
        const view = this.view();
        view.setUint32(count, 0, true);
        view.setUint32(bufSize, 0, true);
        return ERRNO_SUCCESS;
      },
      environ_get: () => ERRNO_SUCCESS,
      clock_time_get: (_clockId, _precision, time) => {
        const nanos = BigInt(Math.round(performance.timeOrigin + performance.now())) * 1_000_000n;
        this.view().setBigUint64(time, nanos, true);
        return ERRNO_SUCCESS;
      },
      random_get: (ptr, len) => {
        // `getRandomValues` takes at most 64 KiB at a time, and not a view of shared memory.
        for (let offset = 0; offset < len; offset += 65536) {
          const chunk = new Uint8Array(Math.min(65536, len - offset));
          crypto.getRandomValues(chunk);
          this.bytes(ptr + offset, chunk.length).set(chunk);
        }
        return ERRNO_SUCCESS;
      },
      sched_yield: () => ERRNO_SUCCESS,
      proc_exit: (code) => {
        throw new Exit(code);
      },
    };
  }

  /** Load `core` and `alloc`. Takes seconds. Returns whether it succeeded. */
  init() {
    return this.exports.rintr_init() === 0;
  }

  /** Run a program. Returns whether it finished without an error. */
  run(code) {
    const source = new TextEncoder().encode(code);
    const ptr = this.exports.rintr_alloc(source.length);
    this.bytes(ptr, source.length).set(source);
    try {
      return this.exports.rintr_run(ptr, source.length) === 0;
    } finally {
      this.exports.rintr_free(ptr, source.length);
    }
  }
}
