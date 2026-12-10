#!/bin/sh
# Rebuild the fixtures of this directory (clang 20.1, GCC 11.4, x86-64 Linux).
set -eu
cd "$(dirname "$0")"
clang -O1 -fno-builtin -shared -fPIC -o frame_walk.so frame_walk.c frame_walk_up.s
strip frame_walk.so
