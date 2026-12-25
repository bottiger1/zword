#!/bin/sh
# shapes.dll, shapes.pdb: shapes.cpp (/O2) built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this
# directory at /tmp/zword-fixtures/typed_shapes (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP shapes.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /PDB:shapes.pdb /PDBALTPATH:shapes.pdb /OUT:shapes.dll shapes.obj
rm -f shapes.obj shapes.lib shapes.exp
