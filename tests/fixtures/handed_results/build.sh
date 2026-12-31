#!/bin/sh
# Compile results.cpp into results.so: an x86-64 ELF shared object with
# functions whose catch handlers leave results in registers. Needs g++
# (checked with 13.3.0).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -O2 -fPIC -shared -fno-stack-protector -fcf-protection=none \
    -Wl,--build-id=none -Wl,-z,noseparate-code -s -o "$out/results.so" "$here/results.cpp"
