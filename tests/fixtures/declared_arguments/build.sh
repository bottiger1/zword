#!/bin/sh
# Build the fixtures of this directory from declared.cpp:
# - declared_gcc.so (g++ 13, -O2, symbols kept) with `./build.sh gcc`;
# - declared.dll (MSVC cl.exe /O2, x64, under Wine with msvc-wine, no PDB)
#   with `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set.
#   `another` comes from an import library made of callees.def.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
        -fno-stack-protector -fcf-protection=none -Wl,-Bsymbolic \
        -Wl,--build-id=none -o declared_gcc.so declared.cpp
    ;;
msvc)
    lib /nologo /machine:x64 /def:callees.def /out:callees.lib
    cl /nologo /O2 /GS- /GR- /MD /LD /Brepro declared.cpp /Fe:declared.dll \
        /link /Brepro callees.lib
    rm -f declared.obj declared.lib declared.exp callees.lib callees.exp
    ;;
esac
