#!/bin/sh
# Builds the fixtures of this directory with g++ 13.3 (C++17, -O2) and the
# ld.lld of zig 0.17.1 (`zig ld.lld`, found as ld.lld on PATH).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-std=c++17 -O2 -fPIC -fno-exceptions -fcf-protection=none -ffunction-sections"
# cross.so: cross.cpp linked with --icf=all, stripped but for its _ZTV
# vtable symbols.
g++ $flags -c "$here/cross.cpp" -o "$out/cross.o"
g++ -shared -fuse-ld=lld -Wl,--icf=all -Wl,-soname,cross.so -o "$out/cross.debug" "$out/cross.o"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/cross.debug" "$out/cross.so"
rm -f "$out/cross.o" "$out/cross.debug"
# tagged.so: tagged.cpp and untagged.cpp, both with debug information,
# not stripped.
g++ $flags -g -c "$here/tagged.cpp" -o "$out/tagged.o"
g++ $flags -g -c "$here/untagged.cpp" -o "$out/untagged.o"
g++ -shared -Wl,-soname,tagged.so -o "$out/tagged.so" "$out/tagged.o" "$out/untagged.o"
rm -f "$out/tagged.o" "$out/untagged.o"
# common.so: common_c.cpp, common_d.cpp and common_e.cpp, all with debug
# information, linked with --icf=all, not stripped.
for unit in common_c common_d common_e; do
    g++ $flags -g -c "$here/$unit.cpp" -o "$out/$unit.o"
done
g++ -shared -fuse-ld=lld -Wl,--icf=all -Wl,-soname,common.so -o "$out/common.so" \
    "$out/common_c.o" "$out/common_d.o" "$out/common_e.o"
rm -f "$out/common_c.o" "$out/common_d.o" "$out/common_e.o"
# held.so: held.cpp linked with --icf=all, stripped but for its _ZTV
# vtable symbols.
g++ $flags -c "$here/held.cpp" -o "$out/held.o"
g++ -shared -fuse-ld=lld -Wl,--icf=all -Wl,-soname,held.so -o "$out/held.debug" "$out/held.o"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/held.debug" "$out/held.so"
rm -f "$out/held.o" "$out/held.debug"
