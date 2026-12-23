#!/bin/sh
# Build the fixtures of this directory from taken.c, linked.c and own.c:
# - taken_gcc.so (gcc 13, -O1 -fipa-ra, both files, an image that defines the library
#   names itself) with `./build.sh gcc`;
# - taken.dll (/O2) and taken_avx.dll (/O2 /arch:AVX), which import them from own.dll (not kept), with
#   `./build.sh msvc` (cl.exe, x64, under Wine with msvc-wine, no PDB),
#   MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    gcc-13 -O1 -fipa-ra -fPIC -shared -nostdlib -fno-builtin -fvisibility=hidden \
        -fno-stack-protector -fcf-protection=none \
        -Wl,--build-id=none -o taken_gcc.so taken.c own.c
    ;;
msvc)
    cl /nologo /O2 /LD /GS- /Brepro own.c /Fe:own.dll /link /Brepro /NODEFAULTLIB /NOENTRY
    cl /nologo /O2 /LD /GS- /Brepro taken.c linked.c own.lib /Fe:taken.dll \
        /link /Brepro /NODEFAULTLIB /NOENTRY
    cl /nologo /O2 /arch:AVX /LD /GS- /Brepro taken.c linked.c own.lib /Fe:taken_avx.dll \
        /link /Brepro /NODEFAULTLIB /NOENTRY
    rm -f own.dll own.obj own.lib own.exp taken.obj linked.obj taken.lib taken.exp taken_avx.lib taken_avx.exp
    ;;
esac
