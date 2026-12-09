#!/bin/sh
# Compile catch.cpp into catch.so: an x86-64 ELF shared object whose
# functions have try blocks with typed catch clauses, a catch of every
# type, a nested try with a rethrow and a function-try-block. The
# standard library is not linked: std::exception's type_info stays an
# import, the others are defined here. Needs zig (checked with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig c++ -target x86_64-linux-gnu -O2 -shared -fPIC \
    -nostdlib -nostdlib++ -s -o "$out/catch.so" "$here/catch.cpp"
