#!/bin/sh
# Build the fixtures of this directory from kept.cpp:
# - kept_gcc.so (g++ 13) with `./build.sh gcc`;
# - kept.dll (MSVC cl.exe, x64, under Wine with msvc-wine) with
#   `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -fno-exceptions \
        -fno-stack-protector -fcf-protection=none \
        -Wl,--build-id=none -o kept_gcc.so kept.cpp
    ;;
msvc)
    cl /nologo /O2 /GS- /GR- /LD /Brepro kept.cpp /Fe:kept.dll \
        /link /Brepro /NODEFAULTLIB /NOENTRY /INCREMENTAL:NO /OPT:NOICF
    rm -f kept.obj kept.lib kept.exp
    ;;
esac
