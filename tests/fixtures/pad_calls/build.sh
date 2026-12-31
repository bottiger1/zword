#!/bin/sh
# Compile calls.cpp into calls.so: an x86-64 ELF shared object whose
# functions make the same call in two arms. Needs g++ (checked with 13.3.0).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -O2 -fPIC -shared -fno-stack-protector -nostdlib -fcf-protection=none \
    -Wl,--build-id=none -Wl,-z,noseparate-code -s -o "$out/calls.so" "$here/calls.cpp"
