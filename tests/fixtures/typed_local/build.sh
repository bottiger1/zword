#!/bin/sh
# local.dll, local.pdb: local.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; local.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_local (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
rm -f local.pdb local.dll local.so
g++-13 -O2 -fPIC -fno-exceptions -g -shared -nostdlib -o local.so local.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP local.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:local.pdb /PDBALTPATH:local.pdb /OUT:local.dll local.obj
rm -f local.obj local.lib local.exp
