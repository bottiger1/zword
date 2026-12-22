#!/bin/sh
# byref.dll, byref.pdb: byref.cpp built by MSVC 14.50 (cl.exe, x64) under Wine
# with msvc-wine, without the C runtime; byref.so: by g++ 13 with its DWARF.
# MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this
# directory at /tmp/zword-fixtures/typed_byref (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fPIC -shared -nostdlib -fno-exceptions -o byref.so byref.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP byref.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /FORCE:UNRESOLVED /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:byref.pdb /PDBALTPATH:byref.pdb /OUT:byref.dll byref.obj
rm -f byref.obj byref.lib byref.exp
