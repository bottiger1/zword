#!/bin/sh
# Compile handed.cpp into handed.so: an x86-64 ELF shared object with
# functions whose catch handlers go back into them. Needs g++ (checked with
# 13.3.0).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -O2 -fPIC -shared -fno-stack-protector -nostdlib -fcf-protection=none \
    -Wl,--build-id=none -Wl,-z,noseparate-code -s -o "$out/handed.so" "$here/handed.cpp"
