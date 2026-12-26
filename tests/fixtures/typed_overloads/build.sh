#!/bin/sh
# overloads.dll, overloads.pdb: overloads.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; overloads.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_overloads (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o overloads.so overloads.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP overloads.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:overloads.pdb /PDBALTPATH:overloads.pdb /OUT:overloads.dll overloads.obj
rm -f overloads.obj overloads.lib overloads.exp
