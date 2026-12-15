#!/bin/sh
# va.so from va.c with gcc (x86-64), no runtime libraries.
set -e
cd "$(dirname "$0")"
gcc -O2 -fPIC -shared -nostdlib -fno-stack-protector -fcf-protection=none \
    -Wl,--build-id=none -o va.so va.c
