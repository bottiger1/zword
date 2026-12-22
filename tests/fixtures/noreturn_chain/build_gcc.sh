#!/bin/sh
# Compile chain.c and throw.cpp into chain_gcc.so and throw_gcc.so with GCC
# 14, linked with the C and C++ libraries.
set -eu
cd "$(dirname "$0")"
gcc-14 -O2 -fvisibility=hidden -shared -fPIC -s -o chain_gcc.so chain.c
g++-14 -O2 -fvisibility=hidden -shared -fPIC -s -o throw_gcc.so throw.cpp
