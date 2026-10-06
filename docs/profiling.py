#!/usr/bin/env python3
"""Summarize a samply profile of rintr. See docs/profiling.md.

    docs/profiling.py <profile.json.gz>                self + inclusive time
    docs/profiling.py <profile.json.gz> callers <fn>   who calls <fn>
    docs/profiling.py <profile.json.gz> inside <outer> how much of each cost is under <outer>

Needs the `.syms.json` sidecar that `--unstable-presymbolicate` writes next to the profile.
Picks the thread running interpreted code, which is not reliably the busiest one.
"""
import bisect, collections, gzip, json, sys


def load(path):
    prof = json.load(gzip.open(path))
    syms = json.load(open(path.replace(".json.gz", ".json.syms.json")))
    strings = syms["string_table"]
    tables = {}
    for entry in syms["data"]:
        rows = []
        for e in entry["symbol_table"]:
            frames = e.get("frames") or []
            index = frames[0].get("function") if frames else e.get("symbol")
            if not isinstance(index, int):
                index = e.get("symbol")
            name = strings[index] if isinstance(index, int) else "UNKNOWN"
            rows.append((e["rva"], e["size"], name))
        rows.sort()
        tables[entry["debug_name"]] = ([r[0] for r in rows], rows)
    return prof, tables


def stack_walker(prof, tables):
    """Pick the thread running interpreted code and return (walk, weights, total)."""
    def frames_of(thread):
        names, funcs = thread["stringArray"], thread["funcTable"]
        res, libs = thread["resourceTable"], prof["libs"]
        cache = {}

        def name_of(frame_index):
            if frame_index in cache:
                return cache[frame_index]
            func = thread["frameTable"]["func"][frame_index]
            raw = names[funcs["name"][func]]
            out = raw
            if raw.startswith("0x"):
                r = funcs["resource"][func]
                lib = None
                if r is not None and r >= 0:
                    li = res["lib"][r]
                    if li is not None:
                        lib = libs[li].get("debugName") or libs[li].get("name")
                if lib in tables:
                    starts, rows = tables[lib]
                    i = bisect.bisect_right(starts, int(raw, 16)) - 1
                    if i >= 0:
                        start, size, sym = rows[i]
                        if int(raw, 16) < start + size or size == 0:
                            out = sym
            cache[frame_index] = out
            return out

        return name_of

    # Execution happens on a thread spawned by call_main_function, which is not reliably the
    # busiest thread -- once execution is fast, startup dominates.
    best, best_hits = None, -1
    for thread in prof["threads"]:
        stacks = thread["samples"]["stack"]
        if not stacks:
            continue
        name_of = frames_of(thread)
        table = thread["stackTable"]
        hits = 0
        for s in stacks[:: max(1, len(stacks) // 200)]:
            cur = s
            while cur is not None:
                if name_of(table["frame"][cur]) == "rintr::execution::call::call_main_function_inner":
                    hits += 1
                    break
                cur = table["prefix"][cur]
        if hits > best_hits:
            best, best_hits = thread, hits
    if best_hits <= 0:
        best = max(prof["threads"], key=lambda t: len(t["samples"]["stack"]))
        print("warning: no interpreted-execution thread found; showing the busiest one\n")

    name_of = frames_of(best)
    table, samples = best["stackTable"], best["samples"]
    weights = samples.get("weight") or [1] * len(samples["stack"])

    def walk():
        for i, s in enumerate(samples["stack"]):
            if s is None:
                continue
            chain, cur = [], s
            while cur is not None:
                chain.append(name_of(table["frame"][cur]))
                cur = table["prefix"][cur]
            yield (weights[i] if weights else 1) or 1, chain

    return walk


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    path = sys.argv[1]
    mode = sys.argv[2] if len(sys.argv) > 2 else "summary"
    walk = stack_walker(*load(path))
    rows = list(walk())
    total = sum(w for w, _ in rows)
    if not total:
        sys.exit("no samples")

    if mode == "summary":
        self_t, incl = collections.Counter(), collections.Counter()
        for w, chain in rows:
            self_t[chain[0]] += w
            for n in set(chain):
                incl[n] += w
        for title, counter in (("SELF", self_t), ("INCLUSIVE (rintr only)", incl)):
            print(f"\n=== {title} — {total} samples ===")
            shown = 0
            for n, c in counter.most_common():
                if title.startswith("INCLUSIVE") and not n.startswith("rintr::"):
                    continue
                print(f"{100 * c / total:6.2f}%  {n[:104]}")
                shown += 1
                if shown >= 25:
                    break
    elif mode == "callers":
        target = sys.argv[3]
        callers, hit = collections.Counter(), 0
        for w, chain in rows:
            for i, n in enumerate(chain):
                if n == target:
                    up = [x for x in chain[i + 1:] if x.startswith("rintr::")]
                    callers[up[0] if up else "??"] += w
                    hit += w
                    break
        print(f"{target}: {100 * hit / total:.1f}% of execution")
        for n, c in callers.most_common(15):
            print(f"  {100 * c / hit:6.2f}%  {n[:100]}")
    elif mode == "inside":
        outer = sys.argv[3]
        incl = collections.Counter()
        for w, chain in rows:
            for n in set(chain):
                incl[n] += w
        print(f"cost of each subtree, and how much of it sits under {outer}:\n")
        for n, c in incl.most_common(40):
            if not n.startswith("rintr::") or n == outer:
                continue
            under = sum(w for w, ch in rows if n in ch and outer in ch)
            print(f"  {100 * c / total:5.1f}%  ({100 * under / total:5.1f}% under)  {n[:84]}")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
