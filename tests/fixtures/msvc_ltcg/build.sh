#!/bin/sh
# ltcg.dll, ltcg.pdb, dead.dll, dead.pdb: ltcg.c and dead.c built by MSVC
# 14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C
# runtime, with whole-program optimization and link-time code generation.
# Run with MSVC's bin/x64 on PATH and WINEPREFIX set, from a fresh copy of
# this directory at /tmp/zword-fixtures/msvc_ltcg (the PDB records the
# object's path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
for name in ltcg dead; do
    cl /nologo /c /O2 /GL /GS- /Z7 /Brepro /TC $name.c
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /LTCG /OPT:REF /OPT:ICF /INCREMENTAL:NO /Brepro \
        /PDB:$name.pdb \
        /PDBALTPATH:$name.pdb /OUT:$name.dll $name.obj
    rm -f $name.obj $name.lib $name.exp
done
