#!/bin/sh
# moved.dll, moved.pdb: moved.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; moved.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_moved (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o moved.so moved.cpp
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP moved.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:moved.pdb /PDBALTPATH:moved.pdb /OUT:moved.dll moved.obj
rm -f moved.obj moved.lib moved.exp
