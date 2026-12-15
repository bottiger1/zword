#!/bin/sh
# Compile anon_a.cpp with debug information and anon_b.cpp without (g++
# 13.3, C++17, -O2, hidden visibility), link them into anon.debug, and strip
# that but for its _ZTV vtable symbols into anon.so.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
flags="-std=c++17 -O2 -fPIC -fvisibility=hidden -fno-exceptions -fno-devirtualize-speculatively"
g++ $flags -g -c "$here/anon_a.cpp" -o "$out/anon_a.o"
g++ $flags -c "$here/anon_b.cpp" -o "$out/anon_b.o"
g++ -shared -Wl,-soname,anon.so -o "$out/anon.debug" "$out/anon_a.o" "$out/anon_b.o"
rm -f "$out/anon_a.o" "$out/anon_b.o"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/anon.debug" "$out/anon.so"
# Compile anon_x.cpp with debug information and anon_y.cpp without, link
# them with ld.lld and --icf=all into fold.debug (An::h of the first and
# An::g of the second become one body), and strip that into fold.so. The
# linker is the ld.lld of zig 0.17.1 (`zig ld.lld`), found as ld.lld on PATH.
fold="$flags -ffunction-sections -fcf-protection=none"
g++ $fold -g -c "$here/anon_x.cpp" -o "$out/anon_x.o"
g++ $fold -c "$here/anon_y.cpp" -o "$out/anon_y.o"
g++ -shared -fuse-ld=lld -Wl,--icf=all -Wl,-soname,fold.so -o "$out/fold.debug" \
    "$out/anon_x.o" "$out/anon_y.o"
rm -f "$out/anon_x.o" "$out/anon_y.o"
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' "$out/fold.debug" "$out/fold.so"
# Compile anon_c.cpp and anon_d.cpp, both with debug information, and link
# them without folding and without stripping: with g++ into two_gcc.so, and
# with clang++ 18 in the other order into two_clang.so.
two="$flags -fcf-protection=none -g"
g++ $two -c "$here/anon_c.cpp" -o "$out/anon_c.o"
g++ $two -c "$here/anon_d.cpp" -o "$out/anon_d.o"
g++ -shared -Wl,-soname,two_gcc.so -o "$out/two_gcc.so" "$out/anon_c.o" "$out/anon_d.o"
two_clang="-std=c++17 -O2 -fPIC -fvisibility=hidden -fno-exceptions -fcf-protection=none -g"
clang++-18 $two_clang -c "$here/anon_c.cpp" -o "$out/anon_c.o"
clang++-18 $two_clang -c "$here/anon_d.cpp" -o "$out/anon_d.o"
clang++-18 -shared -Wl,-soname,two_clang.so -o "$out/two_clang.so" "$out/anon_d.o" "$out/anon_c.o"
rm -f "$out/anon_c.o" "$out/anon_d.o"
