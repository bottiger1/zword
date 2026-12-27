#!/bin/sh
# Builds the images from based.cpp. build.sh gcc: g++ 13 for x86-64 System V,
# with DWARF. build.sh msvc: MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime, with a PDB. Run in this directory.
set -eu
case "$1" in
gcc)
    for level in 1 2 s; do
        g++-13 -O$level -fPIC -fno-exceptions -g -shared -nostdlib \
            -ffile-prefix-map="$PWD"=. -Wl,--build-id=none \
            -o based-o$level.so based.cpp
    done
    ;;
msvc)
    for level in 1 2; do
        # The linker adds to a PDB that is there.
        rm -f based-o$level.pdb
        cl /nologo /c /O$level /GS- /Z7 /Brepro /TP based.cpp
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
            /OPT:NOICF /OPT:NOREF /Brepro /PDB:based-o$level.pdb /PDBALTPATH:based-o$level.pdb \
            /OUT:based-o$level.dll based.obj
        rm -f based.obj based-o$level.lib based-o$level.exp
    done
    ;;
esac
