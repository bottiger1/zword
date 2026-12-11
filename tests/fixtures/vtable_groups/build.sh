#!/bin/sh
# Builds groups.so and shaped.so (x86-64 ELF: g++ 11.4, -O2 -fPIC, hidden
# visibility, -ffunction-sections -fdata-sections, gold with --icf=all,
# stripped) from groups.cpp and shaped.cpp. Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for name in groups shaped; do
    (cd "$here" && g++ -O2 -fPIC -shared -fvisibility=hidden -ffunction-sections -fdata-sections \
        -fno-exceptions -fno-devirtualize-speculatively -fuse-ld=gold -Wl,--icf=all \
        -Wl,-soname,$name.so -o "$tmp/$name.so" $name.cpp)
    strip -o "$out/$name.so" "$tmp/$name.so"
done
