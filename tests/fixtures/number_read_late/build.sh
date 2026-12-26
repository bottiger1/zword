#!/bin/sh
# Builds late.so with GCC 13.
set -e
cd "$(dirname "$0")"
g++-13 -O1 -shared -s -nostdlib -fPIC -fvisibility=hidden -Wl,--build-id=none late.cpp -o late.so
