# Profiling and optimizing the interpreter

How to make interpreted code run faster without guessing. Written after taking
`String::new()` in a 10 000-iteration loop from 1715 µs/iteration to 95 µs/iteration; the
numbers below come from that run, on `aarch64-unknown-linux-gnu`.

## Setup

`samply` is the profiler that works here:

```sh
cargo install samply --locked          # or: cargo binstall samply
echo 1 > /proc/sys/kernel/perf_event_paranoid    # needs root; default 2 is too strict
```

**Callgrind does not work on this binary.** It dies with `brk segment overflow in thread #1:
can't grow to ...` — the interpreter runs programs on a thread with a large stack
(`EXECUTION_STACK_SIZE`, see `src/execution/stack.rs`) and valgrind cannot grow its own
segment to match. Don't spend time on it. `perf` and `cargo flamegraph` are not installed by
default and buy nothing over samply.

## Writing a benchmark

Put the work in a loop with a parameterised count, and keep two copies:

```rust
// bench10k.rs — and bench50k.rs with `< 50000`
use alloc::string::String;
fn main() {
    let mut i = 0;
    while i < 10000 { String::new(); i += 1; }
}
```

## Measuring: use the slope, never the total

Running *any* program through the CLI costs ~2.5 s of fixed startup: `src/main.rs` hard-codes
`set_cache_enabled(false)`, so every run re-parses and re-analyses the whole of `core` and
`alloc`. Once the interpreted work is fast, that startup is most of the wall clock, and a
large improvement looks like noise.

Take the **slope between two iteration counts**, which cancels startup exactly:

```sh
CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_PROFILE_RELEASE_STRIP=none cargo build --release
docs/slope.sh bench10k.rs bench50k.rs 40000 "my change"
# my change      3.321s -> 7.084s   slope=94.1 us/iter
```

Rules that were learned the hard way:

- **Take the minimum of at least three runs, and re-run before believing a result.** Single
  measurements here vary by well over 10%. One sub-step measured 148 µs/iter on its first run
  and 132–138 µs/iter on the next three; the first number was pure noise and would have sent
  the work in the wrong direction.
- **For a real before/after, `git stash` the change and rebuild.** Comparing against a number
  from earlier in the session mixes in machine drift. A 3% change is not measurable any other
  way.
- **Unset `RUST_BACKTRACE`.** It is easy to have set in a shell, and it makes every
  constructed `Error` capture a backtrace. That used to cost 2.4× on this benchmark; the
  hot error paths are gone now, but a new one would silently reappear.
- `cargo test --release` is a *different interpreted workload* from `cargo test`: the
  `ub_checks` default follows rintr's own `cfg!(debug_assertions)`, so a release build does
  not run `core`'s UB precondition checks. Measure release, and run the suite both ways.

## Profiling

`[profile.release]` sets no `debug`, so the env overrides are required — without them every
frame is a bare address:

```sh
CARGO_PROFILE_RELEASE_DEBUG=1 CARGO_PROFILE_RELEASE_STRIP=none cargo build --release
env -u RUST_BACKTRACE samply record --save-only --unstable-presymbolicate \
  -o prof.json.gz --rate 999 ./target/release/rintr bench50k.rs
```

`--unstable-presymbolicate` writes a `prof.json.syms.json` sidecar mapping addresses to
names. Without it the profile looks fine but every symbol is `0x…`.

Then:

```sh
docs/profiling.py prof.json.gz                              # self + inclusive
docs/profiling.py prof.json.gz callers 'rintr::type_::Type::memory_layout'
docs/profiling.py prof.json.gz inside 'rintr::execution::const_::evaluate_const'
```

**The interpreted program runs on a thread spawned by `call_main_function`, and that is not
reliably the busiest thread.** Once execution got fast enough, startup had more samples, and
a profile of "the biggest thread" was really a profile of the parser — which looks plausible
and is completely useless. `docs/profiling.py` picks the thread by looking for
`call_main_function_inner` on its stacks; any other tooling needs the same care.

## Deciding what to fix

Three things decide the order, and all three have burned this project at least once.

**1. Inclusive shares overlap, so rank by what is *independent*.** `inside` reports, for each
subtree, how much of it sits under another one. That is what settled the biggest ordering
question in this work: byte-state tracking looked like 16% of execution and const evaluation
like 60%, but **72% of the tracking cost was inside const evaluation**. Caching consts
deleted most of it for free; optimizing the tracker first would have tuned code that was
about to disappear. Restricting a profile to samples *not* under a subtree also predicts what
the profile will look like after you remove it — that projection was accurate to within two
percentage points across six functions.

**2. Work count is not a proxy for cost.** Making `core`'s UB precondition checks
configurable cut interpreted function bodies per iteration from 100 to 32 — and bought 3%.
The bodies it removed were trivial accessors that allocate nothing and drop nothing, while
the cost sat in drop handling. Judge a change by profile share, not by how much interpreted
code it deletes.

**3. Count the interpreted work anyway, as a separate question.** It answers "did the
interpreter get faster, or did the program get smaller", which the timing alone cannot:

```sh
env -u RUST_BACKTRACE RUST_LOG=rintr::execution=trace \
  ./target/release/rintr bench10k.rs 2>&1 | grep -c "executing block"
```

Note `Body::execute_const` does not log, so this counts function bodies only, not consts.

## Bug shapes that keep recurring here

Every large win in this codebase so far has been one of these. Check for them before
inventing something new.

**A cache whose key is cheap but whose entry is expensive to hand over.** `Cache` and
`CycleProtectedCache` (`src/cache.rs`) return `V` **by clone**. When the value is a deep tree
this is worse than no cache at all: a 100% hit rate on `memory_layouts` still spent 40% of
execution cloning and dropping layout trees, with `MemoryLayout::compute` at 0.0%. Store an
`Arc` in the cache and hand that out — the fix was ~20 lines and cut the benchmark by 46%. If
a profile shows a cache's `get_or_compute` high while its compute function is near zero, this
is what it is.

**A memo sitting below the expensive part of the function.** Two of the larger wins were
this:
`struct_definition` resolved the item by name and verified its bounds *before* consulting
`instantiations.structs`, so the memo only ever saved the final substitution.
`Packages::trait_impls` had no query-level memo at all, only one buried in `check_trait_impl`.
Look at what runs before `get_or_compute`, not just whether a cache exists.

**Caching gated on `knowns`.** The substitution caches deliberately leave the caller's
`Knowns` out of their keys, which is why bounds are verified before the cache is consulted.
A *query*-level cache cannot make that argument — whether a candidate's bounds verify depends
on the caller's knowns. The pattern that works: skip the cache entirely when
`!knowns.is_empty()`. Everything on the execution path passes `Knowns::EMPTY`, so that still
covers the hot case. See `Packages::collect_trait_impls` and `StructType::struct_definition`.

**Diagnostics built on a path that discards them.** "No `Drop` impl" is the *common* answer
during execution, and it was being reported by constructing an `Error` with a `format!`ed
message and a captured backtrace. Where a missing thing is an ordinary answer, give the
lookup a non-`Result` form that returns `None`; where a `Result` is genuinely wanted but
thrown away, pass `ErrorLevel::Minimal`, which turns off backtrace capture.

**A flag that exists but is never read.** `MemoryLayout::needs_drop` was computed and
correct, and `drop_value` never checked it — so every scope exit of a plain `usize` built a
`FunctionDefinition` and ran a full `call_function` before the check two layers down returned
immediately. Worth grepping for layout/metadata fields with no readers. Beware the converse:
`MemoryLayout::is_copy` was unread *and* wrong for nominal types (computed structurally, so a
non-`Copy` struct with `Copy` fields read as `Copy`); using it as-is would have broken move
semantics. An unread field has never been validated.

**Two layers tracking the same thing.** Place-level init flags live as bytes inside the
frame, so setting one went through `MemoryRef::fill`, which recorded in the byte-state tracker
that the flag byte was initialized — two `BTreeMap` inserts to track the tracker. The flag
region is initialized for the frame's life; it needs one tracked write at frame setup and raw
byte access thereafter (`fill_untracked`, `all_bytes_equal_to_untracked`).

## Pitfalls when changing a data structure

From replacing the byte-state tracker's `BTreeMap` with a bitset:

- **Fix correctness separately, and first.** `is_initialized` had a real bug (it never
  consulted the run covering `range.start`, so reads whose start missed a run boundary
  reported initialized). A bitset answers correctly, i.e. *more strictly*, so the swap risked
  surfacing reads that previously passed. Fixing the bug alone, in three lines, and running
  the suite proved nothing depended on it — which de-risked the rewrite for almost no effort.
  Don't bundle a semantic change into a representation change.
- **Check whether any caller relied on the old structure's cost profile.** `Stack::pop_frame`
  uninitialized *everything above the stack pointer*, which a sparse map did with one
  `split_off` but a bitset does as a pass over the whole buffer — ~1 MiB of word clearing per
  function return. The first build hit a 10-minute timeout. Retiring only the popped frame's
  own span is equivalent, because every byte above it was already retired. An operation that
  is O(1) on one representation can be O(n) on another with no type error to warn you.
- **Measure memory, don't assume.** The bitset is eager where the map was lazy, which sounded
  alarming; it is +2 MiB against a 1205 MiB baseline. `git stash` and compare
  `ru_maxrss` rather than reasoning about it.

## Results so far

| | µs/iter | commit |
|---|---|---|
| baseline | 1715 | |
| don't build diagnostics on lookup misses | 1617 | `0b49b45` |
| memoize the trait-impl query | 1165 | `103890f` |
| memoize struct/enum definition resolution | 845 | `e71db87` |
| cache `Rvalue::Const` values | 314 | `572bb6d` |
| make `ub_checks` configurable | 320 | `fef71cc` |
| `MemoryLayout`, `needs_drop`, share layouts by `Arc` | 136 | `37b22e7`..`eae82c9` |
| untracked init flags, bitset byte-state tracker | 95 | `a9dc8ed` |

As of the last entry the remaining cost is the caches' own overhead — `Place::resolve` 27.8%,
`Type::clone` 20.3%, `Cache::get_or_compute` 19.2%, `Type::memory_layout` 16.2% — i.e.
hashing and cloning a recursive `Type` as a cache key on every lookup. The structural answer
is to carry the layout in the lowered representation, the way `Rvalue::Aggregate` already
does, so execution never looks one up by type at all.

## Checklist

After every step:

```sh
cargo fmt
cargo clippy --all-targets -- --deny warnings
cargo test -- --test-threads 1
cargo test --release -- --test-threads 1   # different workload; see above
```

Snapshot churn is a signal, not a formality. A pure performance change should produce none —
if one appears, read the diff rather than accepting it, because it means behaviour moved.
