#!/bin/sh
# Compile layouts.cpp into layouts.so (x86-64 ELF: g++ 13.3, -O2, hidden
# visibility, gold with --icf=all), stripped but for its _ZTV vtable
# symbols, whose sizes give the tables' extent.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
g++ -O2 -fPIC -shared -fvisibility=hidden -ffunction-sections -fno-exceptions \
    -fno-devirtualize-speculatively -fuse-ld=gold -Wl,--icf=all -Wl,-soname,layouts.so \
    -o "$scratch/layouts.so" "$here/layouts.cpp"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$scratch/layouts.so" "$out/layouts.so"
