#!/bin/sh
# Rebuild spill.so (zig 0.17.1).
set -eu
cd "$(dirname "$0")"
zig cc -target x86_64-linux-gnu -O2 -shared -fPIC spill.c -o spill.so
