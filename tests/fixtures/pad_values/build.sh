#!/bin/sh
# Compile pads.cpp into pads.so: an x86-64 ELF shared object with two
# functions whose cleanup reads a preserved register. Needs g++ (checked
# with 13.3.0).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -O2 -fPIC -shared -fno-stack-protector -nostdlib -fcf-protection=none \
    -Wl,--build-id=none -Wl,-z,noseparate-code -s -o "$out/pads.so" "$here/pads.cpp"
