#!/bin/sh
# Builds the images from newed.cpp. build.sh gcc: g++ 13 for x86-64 System V,
# with DWARF. build.sh msvc: MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime, with a PDB. Run in this directory.
set -eu
case "$1" in
gcc)
    for level in 1 2 s; do
        g++-13 -O$level -fPIC -fno-exceptions -g -shared -nostdlib \
            -ffile-prefix-map="$PWD"=. -Wl,--build-id=none \
            -o newed-o$level.so newed.cpp
    done
    ;;
msvc)
    for level in 1 2; do
        # The linker adds to a PDB that is there.
        rm -f newed-o$level.pdb
        cl /nologo /c /O$level /GS- /Z7 /Brepro /TP newed.cpp
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
            '/ALTERNATENAME:??_7type_info@@6B@=?seen@@3HC' /OPT:NOICF /OPT:NOREF /Brepro /PDB:newed-o$level.pdb /PDBALTPATH:newed-o$level.pdb \
            /OUT:newed-o$level.dll newed.obj
        rm -f newed.obj newed-o$level.lib newed-o$level.exp
    done
    ;;
esac
