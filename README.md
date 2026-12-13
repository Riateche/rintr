# `rintr`: a Rust interpreter

`rintr` executes Rust programs without compiling. It doesn't depend on LLVM or rustc. `rintr` is not feature-complete yet, but it can already execute many basic programs (see `tests/integration`).

rintr loads source code of your Rust program and expanded sources of the standard library (currently, `core` and `alloc` only). It overrides only the minimal set of intrinsics and built-in functions and interprets all the remaining code according to Rust semantics.

rintr can run on Wasm. [Try it out in the playground!](https://riateche.github.io/rintr/playground/)

## Usage

Install rintr with `cargo install rintr`.

```bash
$ rintr hello.rs
Hello World!
```

## Supported features

- All basic language constructs.
- Type inference.
- Trait solver.
- Method resolution.
- Allocations.
- Borrow checker (polonius).
- `Drop`.
- `#[repr(C)]`.
- Basic support for crates and dependencies.
- Running `#[test]` tests.
- A subset of `core` and `alloc`.
- `core` intrinsics.
- Dynamic crate reloading (partially supported).

## Not supported yet

- Macro expansion.
- Module files (`mod x;`). Inline modules (`mod x { ... }`) are supported.
- `std` and third-party crates.
- `cargo` projects (`Cargo.toml`, build scripts, targets, etc.).
- Conditional compilation (`#[cfg()]`).
- `#[repr(simd)]`
- `async`-`await`.

Nightly features are only supported to the extent necessary to make the standard library work.

Current implementation relies on `cargo expand` to handle missing features while processing the standard library. This dependency will be removed in the future.

## Future goals

The next updates will target the missing features listed in the previous sections.

Once the language support is more complete, we'll work on making `rintr` suitable for practical applications:

- Plugin or extension systems.
- Restricting access to external resources.
- Mock tests.
- Build scripts.
- Multi-arch tests.

The following features can be added later:

- Hot-reload of the code.
- API to replace or modify any type or value.
- Exposing the host's custom types and values to the interpreted code.
- Resource quotas (e.g. CPU, memory, file, network usage).
- Cross-architecture execution (emulating a different pointer size, OS, target features).

## Development

Install [cargo-insta cli](https://insta.rs/docs/quickstart/) to work with snapshot tests.

See [docs/profiling.md](docs/profiling.md) before optimizing the interpreter: how to measure
without being fooled by the fixed startup cost, how to get a usable profile, and the bug
shapes that have accounted for every large win so far.

## LLM use disclosure and policy

LLMs were used in this project to design some code changes and write some of the code. All the code has been reviewed by the human authors.

We welcome AI-assisted contributions with meaningful, task-specific human supervision. We do not accept contributions from fully autonomous agents or unreviewed LLM output.

LLM use is discouraged in human-facing texts, such as pull request descriptions, issues, comments, documentation and readme files.

## License

Licensed under either of <a href="LICENSE-APACHE">Apache License, Version
2.0</a> or <a href="LICENSE-MIT">MIT license</a> at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
