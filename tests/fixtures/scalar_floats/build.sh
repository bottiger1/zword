#!/bin/sh
# Build the images of this directory from scalar_floats.cpp and kept_float.cpp:
# - gcc_o2.so and kept_float.so (gcc 13) with `./build.sh gcc`;
# - msvc_o2.dll (MSVC cl.exe, x64, under Wine with msvc-wine, no PDB) with
#   `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O2 -fPIC -shared -fvisibility=hidden -ffp-contract=off -fno-exceptions \
        -fno-stack-protector -fcf-protection=none -Wl,--build-id=none \
        -o gcc_o2.so scalar_floats.cpp
    g++-13 -O1 -fPIC -shared -s -nostdlib -fvisibility=hidden -Wl,--build-id=none \
        -o kept_float.so kept_float.cpp
    ;;
msvc)
    cl /nologo /O2 /MD /LD /GS- /Brepro scalar_floats.cpp /Fe:msvc_o2.dll /link /Brepro
    rm -f scalar_floats.obj msvc_o2.lib msvc_o2.exp
    ;;
esac
