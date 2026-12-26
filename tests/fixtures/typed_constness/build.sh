#!/bin/sh
# constness.dll, constness.pdb: constness.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; constness.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_constness (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o constness.so constness.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP constness.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:constness.pdb /PDBALTPATH:constness.pdb /OUT:constness.dll constness.obj
rm -f constness.obj constness.lib constness.exp
