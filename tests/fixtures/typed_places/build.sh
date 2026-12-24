#!/bin/sh
# places.dll, places.pdb: slots.cpp (/O1) and numbers.cpp (/O2) built by MSVC
# 14.50 (cl.exe, x64) under Wine with msvc-wine, without the C runtime.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this
# directory at /tmp/zword-fixtures/typed_places (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O1 /GS- /Z7 /Brepro /TP slots.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP numbers.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /PDB:places.pdb /PDBALTPATH:places.pdb /OUT:places.dll slots.obj numbers.obj
rm -f slots.obj numbers.obj places.lib places.exp
