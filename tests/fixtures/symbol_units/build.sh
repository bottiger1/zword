#!/bin/sh
# units.so: units.cpp by g++ 13, with its symbol table and no debug
# information.
set -eu
cd "$(dirname "$0")"
g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-asynchronous-unwind-tables -o units.so units.cpp
