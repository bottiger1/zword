#!/bin/sh
# Build the fixtures of this directory from low.cpp:
# - low_o1.dll (/O1) and low_o2.dll (/O2) with `./build.sh msvc`: MSVC 14.50
#   (cl.exe, x64) under Wine with msvc-wine, no runtime and no PDB; its
#   bin/x64 on PATH and WINEPREFIX set;
# - low_o1.so (-O1) and low_o2.so (-O2) with `./build.sh gcc` (g++ 13).
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for level in 1 2; do
        g++-13 -O$level -fPIC -shared -nostdlib -fvisibility=hidden -fno-exceptions \
            -fno-stack-protector -fcf-protection=none -s \
            -Wl,--build-id=none -o low_o$level.so low.cpp
    done
    ;;
msvc)
    for level in 1 2; do
        cl /nologo /c /O$level /GS- /Brepro /TP low.cpp
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
            /Brepro /OUT:low_o$level.dll low.obj
        rm -f low.obj low_o$level.lib low_o$level.exp
    done
    ;;
esac
