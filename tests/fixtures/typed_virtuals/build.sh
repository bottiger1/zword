#!/bin/sh
# virtuals.dll, virtuals.pdb: virtuals.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; virtuals.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_virtuals (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
    -fno-devirtualize-speculatively -o virtuals.so virtuals.cpp
cl /nologo /c /O2 /GR- /GS- /Z7 /Brepro /TP virtuals.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:virtuals.pdb /PDBALTPATH:virtuals.pdb /OUT:virtuals.dll virtuals.obj
rm -f virtuals.obj virtuals.lib virtuals.exp
