#!/bin/sh
# order.dll, order.pdb: order.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; order.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /tmp/zword-fixtures/typed_order (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-exceptions -fno-rtti -fno-devirtualize-speculatively -fno-threadsafe-statics -g -shared -nostdlib -o order.so order.cpp
cl /nologo /GR- /Zc:threadSafeInit- /c /O2 /GS- /Z7 /Brepro /TP order.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:order.pdb /PDBALTPATH:order.pdb /OUT:order.dll order.obj
rm -f order.obj order.lib order.exp
