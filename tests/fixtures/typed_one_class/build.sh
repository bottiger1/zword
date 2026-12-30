#!/bin/sh
# classes.dll, classes.pdb: classes.cpp built by MSVC 14.50 (cl.exe, x64) under
# Wine with msvc-wine, without the C runtime; classes.so: by g++ 13 with its
# DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy of
# this directory at /root/zb/w/imp9/fx/typed_one_class (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -fno-rtti -fvisibility=hidden -fno-exceptions -g -shared -nostdlib -o classes.so classes.cpp
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP classes.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:classes.pdb /PDBALTPATH:classes.pdb /OUT:classes.dll classes.obj
rm -f classes.obj classes.lib classes.exp
