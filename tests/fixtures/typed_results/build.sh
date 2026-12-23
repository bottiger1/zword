#!/bin/sh
# results.dll, results.pdb: results.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; results.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_results (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -fno-strict-aliasing -fwrapv -g -shared -nostdlib \
    -o results.so results.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP results.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:results.pdb /PDBALTPATH:results.pdb \
    /OUT:results.dll results.obj
rm -f results.obj results.lib results.exp
