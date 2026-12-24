#!/bin/sh
# slots.dll, slots.pdb: slots.cpp and lib.cpp (no debug information) built by
# MSVC 14.50 (cl.exe, x64) under Wine with msvc-wine, without the C runtime.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this
# directory at /tmp/zword-fixtures/typed_slots (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
# The linker adds to a PDB that is there.
rm -f slots.pdb
cl /nologo /c /O2 /GS- /GR- /Brepro /TP lib.cpp
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP slots.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:slots.pdb /PDBALTPATH:slots.pdb \
    /OUT:slots.dll slots.obj lib.obj
rm -f slots.obj lib.obj slots.lib slots.exp
