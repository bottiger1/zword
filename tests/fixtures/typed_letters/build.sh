#!/bin/sh
# letters.so: letters.cpp built by g++ 13 with its DWARF.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o letters.so letters.cpp
