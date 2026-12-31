#!/bin/sh
# Build the fixtures of this directory from crossed.cpp:
# - crossed_o1.so, crossed_o2.so and crossed_os.so (g++ 13) with `./build.sh gcc`;
# - crossed_o1.dll (/O1) and crossed_o2.dll (/O2) (MSVC cl.exe, x64, under Wine with msvc-wine) with
#   `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set. No runtime, no PDB.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for level in 1 2 s; do
        g++-13 -O$level -fPIC -shared -nostdlib -fvisibility=hidden -fno-exceptions \
            -fno-stack-protector -fcf-protection=none -Wl,--build-id=none -o crossed_o$level.so crossed.cpp
    done
    ;;
msvc)
    for level in 1 2; do
        cl /nologo /O$level /Gy /LD /GS- /GR- /Brepro crossed.cpp /Fe:crossed_o$level.dll \
            /link /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO
    done
    rm -f crossed.obj crossed_o*.lib crossed_o*.exp
    ;;
esac
