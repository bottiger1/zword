#!/bin/sh
# build.sh gcc: rounding.so, with DWARF in it (gcc 13.3.0).
# build.sh msvc: rounding.dll and rounding.pdb by MSVC 14.50 (cl.exe
# 19.50.35741, x64) under Wine with msvc-wine, without the C runtime. Run
# with MSVC's bin/x64 on PATH and WINEPREFIX set, from a fresh copy of this
# directory at /tmp/zword-fixtures/rounding_mode (the PDB records the
# object's path).
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    gcc -O2 -g -fPIC -fcf-protection=none -fvisibility=hidden -shared -nostdlib \
        -Wl,--build-id=none -Wl,-Bsymbolic -o rounding.so rounding.c
    ;;
msvc)
    cl /nologo /c /O2 /GS- /Z7 /fp:strict /Brepro /TC rounding.c
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /OPT:REF /OPT:NOICF \
        /INCREMENTAL:NO /Brepro /PDB:rounding.pdb /PDBALTPATH:rounding.pdb \
        /OUT:rounding.dll rounding.obj
    rm -f rounding.obj rounding.lib rounding.exp
    ;;
esac
