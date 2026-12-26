#!/bin/sh
# overlap.dll, overlap.pdb: overlap.cpp and copies.asm built by MSVC 14.50
# (cl.exe and ml64.exe) under Wine with msvc-wine, without the C runtime.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this
# directory at /tmp/zword-fixtures/typed_overlap (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP overlap.cpp
ml64 /nologo /c /Zi /Brepro copies.asm
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:overlap.pdb /PDBALTPATH:overlap.pdb \
    /OUT:overlap.dll overlap.obj copies.obj
rm -f overlap.obj copies.obj overlap.lib overlap.exp
