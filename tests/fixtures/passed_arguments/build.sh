#!/bin/sh
# Build the fixtures of this directory from passed.cpp and stacked.cpp:
# - passed_gcc.so (g++ 13) with `./build.sh gcc`;
# - stacked_gcc.so and stacked.dll from stacked.cpp, the same way;
# - passed.dll (/O2) and passed_o1.dll (/O1) (MSVC cl.exe, x64, under Wine
#   with msvc-wine, FH3 tables, no PDB) with `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -fno-exceptions \
        -fno-stack-protector -fcf-protection=none \
        -Wl,--build-id=none -o passed_gcc.so passed.cpp
    g++-13 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -fno-exceptions \
        -fno-stack-protector -fcf-protection=none \
        -Wl,--build-id=none -o stacked_gcc.so stacked.cpp
    ;;
msvc)
    cl /nologo /O2 /EHs /MD /LD /GS- /GR- /d2FH4- /Brepro passed.cpp \
        /Fe:passed.dll /link /Brepro
    cl /nologo /O1 /EHs /MD /LD /GS- /GR- /d2FH4- /Brepro passed.cpp \
        /Fe:passed_o1.dll /link /Brepro
    cl /nologo /O2 /EHs /MD /LD /GS- /GR- /Brepro stacked.cpp \
        /Fe:stacked.dll /link /Brepro
    rm -f stacked.obj stacked.lib stacked.exp
    rm -f passed.obj passed*.lib passed*.exp
    ;;
esac
