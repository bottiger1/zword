#!/bin/sh
# Compile guard.cpp into guard.so: an x86-64 ELF shared object whose
# functions have a stack canary and a cleanup. Needs g++ (checked with
# 13.3.0).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -O2 -fPIC -shared -fstack-protector-all -nostdlib -fcf-protection=none \
    -Wl,--build-id=none -Wl,-z,noseparate-code -s -o "$out/guard.so" "$here/guard.cpp"
