#!/bin/sh
# Rebuilds sret.so from sret.cpp (zig 0.17.1).
set -e
cd "$(dirname "$0")"
zig c++ -target x86_64-linux-gnu -O2 -fvisibility=hidden -shared -fPIC \
    -nostdlib -nostdlib++ -o sret.so sret.cpp
