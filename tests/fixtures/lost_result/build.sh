#!/bin/sh
# build.sh gcc: lost.so and float.so, with DWARF in them (gcc 13.3.0).
# build.sh msvc: lost.dll and lost.pdb by MSVC 14.50 (cl.exe 19.50.35741,
# x64) under Wine with msvc-wine, without the C runtime, with whole-program
# optimization and link-time code generation. Run with MSVC's bin/x64 on
# PATH and WINEPREFIX set, from a fresh copy of this directory at
# /tmp/zword-fixtures/lost_result (the PDB records the object's path).
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    gcc -O2 -g -fPIC -fcf-protection=none -fvisibility=hidden -shared -nostdlib \
        -Wl,--build-id=none -o lost.so lost.c
    gcc -O2 -g -fPIC -fcf-protection=none -fvisibility=hidden -shared -nostdlib \
        -Wl,--build-id=none -o float.so float.c
    ;;
msvc)
    cl /nologo /c /O2 /GL /GS- /Z7 /Brepro /TC lost.c
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /LTCG /OPT:REF /OPT:ICF \
        /INCREMENTAL:NO /Brepro /PDB:lost.pdb /PDBALTPATH:lost.pdb /OUT:lost.dll lost.obj
    rm -f lost.obj lost.lib lost.exp
    ;;
esac
