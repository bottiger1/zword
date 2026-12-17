#!/bin/sh
# fold.dll, fold.pdb: fold.c built by MSVC 14.50 (cl.exe 19.50.35741, x64)
# under Wine with msvc-wine, without the C runtime, with identical code
# folding. Run with MSVC's bin/x64 on PATH and WINEPREFIX set, from a fresh
# copy of this directory at /tmp/zword-fixtures/msvc_fold (the PDB records
# the object's path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Z7 /Brepro /TC fold.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /OPT:REF /OPT:ICF /INCREMENTAL:NO /Brepro \
    /PDB:fold.pdb \
    /PDBALTPATH:fold.pdb /OUT:fold.dll fold.obj
rm -f fold.obj fold.lib fold.exp
