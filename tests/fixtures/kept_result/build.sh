#!/bin/sh
# build.sh gcc: kept.so, with DWARF in it (gcc 13.3.0).
# build.sh msvc: kept.dll and kept.pdb by MSVC 14.50 (cl.exe 19.50.35741,
# x64) under Wine with msvc-wine, without the C runtime, with whole-program
# optimization and link-time code generation. Run with MSVC's bin/x64 on
# PATH and WINEPREFIX set, from a fresh copy of this directory at
# /tmp/zword-fixtures/kept_result (the PDB records the object's path).
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    gcc -O2 -g -fPIC -fcf-protection=none -fvisibility=hidden -shared -nostdlib \
        -Wl,--build-id=none -o kept.so kept.c
    ;;
msvc)
    cl /nologo /c /O2 /GL /GS- /Z7 /Brepro /TC kept.c
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /LTCG /OPT:REF /OPT:ICF \
        /INCREMENTAL:NO /Brepro /PDB:kept.pdb /PDBALTPATH:kept.pdb /OUT:kept.dll kept.obj
    rm -f kept.obj kept.lib kept.exp
    ;;
esac
