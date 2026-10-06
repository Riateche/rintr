#!/bin/sh
# Marginal cost per interpreted loop iteration, with the ~2.5s fixed startup cancelled out.
# See docs/profiling.md.
#
#   docs/slope.sh <small.rs> <large.rs> <iteration difference> [label]
#
# e.g. docs/slope.sh bench10k.rs bench50k.rs 40000 "my change"
set -eu
small=$1; large=$2; diff=$3; label=${4:-slope}

# Minimum of three runs: wall clock on a loaded machine varies by well over 10%.
best() {
    m=""
    for _ in 1 2 3; do
        s=$(date +%s%N)
        env -u RUST_BACKTRACE ./target/release/rintr "$1" >/dev/null 2>&1
        e=$(date +%s%N)
        v=$(awk -v a="$s" -v b="$e" 'BEGIN{printf "%.3f",(b-a)/1e9}')
        m=$(awk -v x="${m:-$v}" -v y="$v" 'BEGIN{print (y<x)?y:x}')
    done
    echo "$m"
}

ts=$(best "$small"); tl=$(best "$large")
awk -v a="$ts" -v b="$tl" -v n="$diff" -v l="$label" \
    'BEGIN{printf "%-16s %ss -> %ss   slope=%.1f us/iter\n", l, a, b, (b-a)*1e6/n}'
