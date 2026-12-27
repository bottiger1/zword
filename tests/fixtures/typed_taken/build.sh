#!/bin/sh
# taken.dll, taken.pdb: taken.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; taken.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_taken (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -fno-rtti -fno-devirtualize-speculatively -fno-threadsafe-statics -g -shared -nostdlib -o taken.so taken.cpp
cl /nologo /GR- /Zc:threadSafeInit- /c /O2 /GS- /Z7 /Brepro /TP taken.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:taken.pdb /PDBALTPATH:taken.pdb /OUT:taken.dll taken.obj
rm -f taken.obj taken.lib taken.exp
