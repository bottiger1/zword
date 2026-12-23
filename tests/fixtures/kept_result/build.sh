#!/bin/sh
# build.sh gcc: kept.so, with DWARF in it (gcc 13.3.0).
# build.sh lines: lines.so, the same with -g1, whose DWARF names functions
# without their parameters and types.
# build.sh msvc: kept.dll with kept.pdb, and old.dll with old.pdb, by MSVC
# 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C
# runtime, with whole-program optimization and link-time code generation. Run with MSVC's bin/x64 on
# PATH and WINEPREFIX set, from a fresh copy of this directory at
# /tmp/zword-fixtures/kept_result (the PDB records the object's path).
# deep.so, deep.dll and olddeep.dll (with deep.pdb and olddeep.pdb) are the
# same sources with -DDEEP.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    gcc -O2 -g -fPIC -fcf-protection=none -fvisibility=hidden -shared -nostdlib \
        -Wl,--build-id=none -o kept.so kept.c
    gcc -O2 -g -DDEEP -fPIC -fcf-protection=none -fvisibility=hidden -shared -nostdlib \
        -Wl,--build-id=none -o deep.so kept.c
    ;;
lines)
    gcc -O2 -g1 -fPIC -fcf-protection=none -fvisibility=hidden -shared -nostdlib \
        -Wl,--build-id=none -o lines.so kept.c
    ;;
msvc)
    for name in kept old deep olddeep; do
        case $name in
        deep) source=kept.c define=/DDEEP ;;
        olddeep) source=old.c define=/DDEEP ;;
        *) source=$name.c define= ;;
        esac
        cl /nologo /c /O2 /GL /GS- /Z7 /Brepro $define /TC $source /Fo$name.obj
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /LTCG /OPT:REF /OPT:ICF \
            /INCREMENTAL:NO /Brepro /PDB:$name.pdb /PDBALTPATH:$name.pdb /OUT:$name.dll $name.obj
        rm -f $name.obj $name.lib $name.exp
    done
    ;;
esac
