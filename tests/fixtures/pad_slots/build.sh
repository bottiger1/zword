#!/bin/sh
# Compile slots.cpp into slots.so: an x86-64 ELF shared object with
# functions whose body and catch handlers use variables in the frame. Needs
# g++ (checked with 13.3.0).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
g++ -O1 -fPIC -shared -fno-stack-protector -nostdlib -fcf-protection=none \
    -Wl,--build-id=none -Wl,-z,noseparate-code -s -o "$out/slots.so" "$here/slots.cpp"
