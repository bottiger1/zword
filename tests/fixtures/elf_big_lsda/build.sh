#!/bin/sh
# Compile big.cpp into big.so: an x86-64 ELF shared object with one
# function whose call-site table is larger than 4 KiB. Needs zig (checked
# with 0.17.1).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
zig c++ -target x86_64-linux-gnu -O2 -shared -fPIC \
    -nostdlib -nostdlib++ -s -o "$out/big.so" "$here/big.cpp"
