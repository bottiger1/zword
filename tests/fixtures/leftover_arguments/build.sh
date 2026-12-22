#!/bin/sh
# Build the fixtures of this directory from leftover.cpp:
# - leftover_gcc.so (g++) with `./build.sh gcc`;
# - leftover.dll (MSVC cl.exe, x64, under Wine with msvc-wine), no PDB,
#   with `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set. The
#   callees come from an import library made of callees.def.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++ -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
        -fno-stack-protector -fcf-protection=none -fno-threadsafe-statics \
        -Wl,--build-id=none -o leftover_gcc.so leftover.cpp
    ;;
msvc)
    lib /nologo /machine:x64 /def:callees.def /out:callees.lib
    cl /nologo /O2 /GS- /GR- /MD /LD /Brepro leftover.cpp /Fe:leftover.dll \
        /link /Brepro callees.lib
    rm -f leftover.obj leftover.lib leftover.exp callees.lib callees.exp
    ;;
esac
