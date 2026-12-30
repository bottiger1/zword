#!/bin/sh
# Build the fixtures of this directory from values.cpp:
# - values_o1.so to values_o3.so (g++ 13) with `./build.sh gcc`;
# - values_o1.dll (/O1) and values_o2.dll (/O2) (MSVC cl.exe, x64, under Wine with msvc-wine) with
#   `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set. No runtime, no PDB.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for level in 1 2 3; do
        g++-13 -O$level -fPIC -shared -nostdlib -fvisibility=hidden -fno-exceptions \
            -fno-stack-protector -fcf-protection=none -Wl,--build-id=none -o values_o$level.so values.cpp
    done
    ;;
msvc)
    for level in 1 2; do
        cl /nologo /O$level /Gy /LD /GS- /GR- /Brepro values.cpp /Fe:values_o$level.dll \
            /link /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO
    done
    rm -f values.obj values_o*.lib values_o*.exp
    ;;
esac
