#!/bin/sh
# Builds the images from refs.cpp:
# - refs_gcc.so: g++-13 (Ubuntu 13.3.0), -O1, with `./build.sh gcc`;
# - refs.dll and refs.pdb: MSVC 14.50 (cl.exe 19.50, x64, under Wine with
#   msvc-wine), with `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX
#   set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O1 -g -fPIC -shared -nostdlib -fno-stack-protector \
        -fcf-protection=none -fvisibility=hidden -Wl,--build-id=none \
        -fdebug-prefix-map="$PWD=." -o refs_gcc.so refs.cpp
    ;;
msvc)
    cl /nologo /O2 /GS- /LD /Zi /Brepro refs.cpp /Fe:refs.dll /link \
        /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /PDBALTPATH:refs.pdb
    rm -f refs.obj refs.lib refs.exp vc140.pdb
    ;;
esac
