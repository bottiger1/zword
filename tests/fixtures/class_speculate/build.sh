#!/bin/sh
# Compile speculate.cpp (g++ 13.3, C++17, -O2, hidden visibility, no CET)
# into speculate.debug, and strip that but for its _ZTV vtable symbols into
# speculate.so.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -std=c++17 -O2 -fPIC -fvisibility=hidden -fno-exceptions -fcf-protection=none -g \
    -shared -Wl,-soname,speculate.so -o "$out/speculate.debug" "$here/speculate.cpp"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/speculate.debug" "$out/speculate.so"
# guard.cpp, twice: g++ with default visibility (the tested address is read
# from the GOT) into guard_got.so, and clang++ 18 with hidden visibility (the
# table read as a typed pointer, guards nested) into guard_clang.so; each
# stripped but for its _ZTV vtable symbols.
g++ -std=c++17 -O2 -fPIC -fno-exceptions -fcf-protection=none -g \
    -shared -Wl,-soname,guard_got.so -o "$out/guard_got.debug" "$here/guard.cpp"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/guard_got.debug" "$out/guard_got.so"
clang++-18 -std=c++17 -O2 -fPIC -fvisibility=hidden -fno-exceptions -fcf-protection=none -g \
    -shared -Wl,-soname,guard_clang.so -o "$out/guard_clang.debug" "$here/guard.cpp"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/guard_clang.debug" "$out/guard_clang.so"
rm -f "$out/guard_got.debug" "$out/guard_clang.debug"
# hook.cpp with g++ and default visibility into hook.so, stripped but for its
# _ZTV vtable symbols: the slot is compared with a writable pointer in .data.
g++ -std=c++17 -O2 -fPIC -fno-exceptions -fcf-protection=none -g \
    -shared -Wl,-soname,hook.so -o "$out/hook.debug" "$here/hook.cpp"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/hook.debug" "$out/hook.so"
rm -f "$out/hook.debug"
