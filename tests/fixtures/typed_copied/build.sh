#!/bin/sh
# copied.dll, copied.pdb: copied.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; copied.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_copied (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o copied.so copied.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP copied.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:copied.pdb /PDBALTPATH:copied.pdb /OUT:copied.dll copied.obj
rm -f copied.obj copied.lib copied.exp
