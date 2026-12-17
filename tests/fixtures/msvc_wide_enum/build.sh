#!/bin/sh
# wide.dll, wide.pdb: wide.c built by MSVC 14.50 (cl.exe 19.50.35741, x64)
# under Wine with msvc-wine, without the C runtime. Run with MSVC's bin/x64
# on PATH and WINEPREFIX set, from a copy of this directory at
# /tmp/zword-fixtures/msvc_wide_enum (the PDB records the object's path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Z7 /Brepro /TC wide.c
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /Brepro \
    /PDB:wide.pdb \
    /PDBALTPATH:wide.pdb /OUT:wide.dll wide.obj
rm -f wide.obj wide.lib wide.exp
