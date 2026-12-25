#!/bin/sh
# Builds record.so from record.cpp: g++-13 (Ubuntu 13.3.0), -O2, stripped.
set -eu
cd "$(dirname "$0")"
[ "${1:-gcc}" = gcc ] || exit 0
g++-13 -O2 -fPIC -shared -nostdlib -fno-stack-protector -fcf-protection=none \
    -fvisibility=hidden -Wl,--build-id=none -s -o record.so record.cpp
