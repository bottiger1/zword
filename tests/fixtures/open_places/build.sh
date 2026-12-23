#!/bin/sh
# Build the fixtures of this directory from places.cpp:
# - places_gcc.so (g++ 13, -O2 without inlining, symbols kept) with `./build.sh gcc`;
# - numbers_gcc.so (-O1) from numbers.cpp, the same way;
# - places.dll (MSVC cl.exe /O2, x64, under Wine with msvc-wine, no PDB)
#   and joined.dll from joined.cpp, the same way, with `./build.sh msvc`,
#   MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O2 -fno-inline -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
        -fno-stack-protector -fcf-protection=none -Wl,-Bsymbolic \
        -Wl,--build-id=none -o places_gcc.so places.cpp
    g++-13 -O1 -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
        -fno-stack-protector -fcf-protection=none -Wl,-Bsymbolic \
        -Wl,--build-id=none -o numbers_gcc.so numbers.cpp
    ;;
msvc)
    cl /nologo /O2 /GS- /GR- /MD /LD /Brepro places.cpp /Fe:places.dll \
        /link /Brepro
    cl /nologo /O2 /GS- /GR- /MD /LD /Brepro joined.cpp /Fe:joined.dll \
        /link /Brepro
    rm -f places.obj places.lib places.exp joined.obj joined.lib joined.exp
    ;;
esac
