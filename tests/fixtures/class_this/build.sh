#!/bin/sh
# shared.so: shared.cpp with g++ 13.3 (C++17, -O2, -ffunction-sections),
# linked by the ld.lld of zig 0.17.1 (`zig ld.lld`, found as ld.lld on PATH)
# with --icf=all and stripped but for its _ZTV vtable symbols. The build is
# reproducible in one directory.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -std=c++17 -O2 -fPIC -fno-exceptions -fcf-protection=none -ffunction-sections \
    -c "$here/shared.cpp" -o "$out/shared.o"
g++ -shared -fuse-ld=lld -Wl,--icf=all -Wl,-soname,shared.so -o "$out/shared.debug" "$out/shared.o"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/shared.debug" "$out/shared.so"
rm -f "$out/shared.o" "$out/shared.debug"
