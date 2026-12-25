#!/bin/sh
# Builds the images from names.cpp:
# - names_gcc.so: g++-13 (Ubuntu 13.3.0), -O1, with `./build.sh gcc`;
# - names.dll and names.pdb: MSVC 14.50 (cl.exe 19.50, x64, under Wine with
#   msvc-wine), with `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX
#   set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O1 -g -fPIC -shared -nostdlib -fno-stack-protector \
        -fcf-protection=none -fvisibility=hidden -Wl,--build-id=none \
        -fdebug-prefix-map="$PWD=." -o names_gcc.so names.cpp
    ;;
msvc)
    cl /nologo /O2 /GS- /LD /Zi /Brepro names.cpp /Fe:names.dll /link \
        /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /PDBALTPATH:names.pdb
    rm -f names.obj names.lib names.exp vc140.pdb
    ;;
esac
