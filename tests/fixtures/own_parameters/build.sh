#!/bin/sh
# Build the fixtures of this directory from own.cpp:
# - own_gcc.so (g++ 13, -O2, symbols kept) with `./build.sh gcc`;
# - own.dll (MSVC cl.exe /O2, x64, under Wine with msvc-wine, no PDB) with
#   `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
        -fno-stack-protector -fcf-protection=none -Wl,-Bsymbolic \
        -Wl,--build-id=none -o own_gcc.so own.cpp
    ;;
msvc)
    cl /nologo /O2 /GS- /GR- /LD /Zl /Brepro own.cpp /Fe:own.dll \
        /link /Brepro /NOENTRY
    rm -f own.obj own.lib own.exp
    ;;
esac
