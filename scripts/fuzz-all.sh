#!/usr/bin/env bash
# Run every fuzz target for a short while, one after another, and stop at
# the first that finds a crash, a hang or runaway memory.
#
#   scripts/fuzz-all.sh [seconds per target, default 20] [target ...]
#
# Needs the nightly toolchain and cargo-fuzz (cargo install cargo-fuzz).
# On Windows the address sanitizer's runtime, which ships with Visual
# Studio's C++ tools, must be on PATH.

set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

seconds="${1:-20}"
shift || true

# Build for the toolchain's own system. A prebuilt cargo-fuzz picks the one
# it was built for, which on Linux is musl, and the sanitizer cannot link
# against a static libc.
host="$(rustc +nightly -vV | sed -n 's/^host: //p' | tr -d '\r')"

if [[ $# -gt 0 ]]; then
    targets=("$@")
else
    mapfile -t targets < <(cargo +nightly fuzz list | tr -d '\r')
fi

cargo +nightly fuzz build --target "$host"

for target in "${targets[@]}"; do
    printf '\n\033[1;36m[fuzz]\033[0m %s for %ss\n' "$target" "$seconds"
    # A single input that takes over ten seconds, or over 2 GB, is a find.
    cargo +nightly fuzz run --target "$host" "$target" -- \
        -max_total_time="$seconds" \
        -timeout=10 \
        -rss_limit_mb=2048 \
        -print_final_stats=1 2>&1 | grep -E '^(stat::number_of_executed_units|stat::peak_rss_mb|Done |==|SUMMARY|ERROR|artifact_prefix|Test unit|thread .* panicked)' || true
    if compgen -G "fuzz/artifacts/$target/*" >/dev/null; then
        printf '\n\033[1;31m[fuzz]\033[0m %s left an input in fuzz/artifacts/%s\n' "$target" "$target"
        exit 1
    fi
done

printf '\n\033[1;32m[fuzz] every target held\033[0m\n'
