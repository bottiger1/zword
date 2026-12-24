#!/bin/sh
# Build the fixtures of this directory from taken.c, linked.c, own.c, carried.c,
# pair.cpp, kept_float.c and kept_result.cpp:
# - taken_gcc.so (gcc 13, -O1 -fipa-ra, both files, an image that defines the library
#   names itself), carried_gcc.so and kept_float_gcc.so (-O2) and pair_gcc.so and
#   kept_result_gcc.so (g++ 13, -O2) with
#   `./build.sh gcc`;
# - taken.dll (/O2) and taken_avx.dll (/O2 /arch:AVX), which import them from own.dll (not kept), and carried.dll and kept_float.dll (/O2) with
#   `./build.sh msvc` (cl.exe, x64, under Wine with msvc-wine, no PDB),
#   MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    gcc-13 -O1 -fipa-ra -fPIC -shared -nostdlib -fno-builtin -fvisibility=hidden \
        -fno-stack-protector -fcf-protection=none \
        -Wl,--build-id=none -o taken_gcc.so taken.c own.c
    gcc-13 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -Wl,--build-id=none \
        -o carried_gcc.so carried.c
    g++-13 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -Wl,--build-id=none \
        -o pair_gcc.so pair.cpp
    gcc-13 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -Wl,--build-id=none \
        -o kept_float_gcc.so kept_float.c
    g++-13 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -Wl,--build-id=none \
        -o kept_result_gcc.so kept_result.cpp
    ;;
msvc)
    cl /nologo /O2 /LD /GS- /Brepro own.c /Fe:own.dll /link /Brepro /NODEFAULTLIB /NOENTRY
    cl /nologo /O2 /LD /GS- /Brepro taken.c linked.c own.lib /Fe:taken.dll \
        /link /Brepro /NODEFAULTLIB /NOENTRY
    cl /nologo /O2 /arch:AVX /LD /GS- /Brepro taken.c linked.c own.lib /Fe:taken_avx.dll \
        /link /Brepro /NODEFAULTLIB /NOENTRY
    cl /nologo /O2 /LD /GS- /Brepro carried.c /Fe:carried.dll /link /Brepro /NODEFAULTLIB /NOENTRY
    cl /nologo /O2 /LD /GS- /Brepro kept_float.c /Fe:kept_float.dll \
        /link /Brepro /NODEFAULTLIB /NOENTRY
    rm -f carried.obj carried.lib carried.exp kept_float.obj kept_float.lib kept_float.exp
    rm -f own.dll own.obj own.lib own.exp taken.obj linked.obj taken.lib taken.exp taken_avx.lib taken_avx.exp
    ;;
esac
