#!/bin/sh
# members.so: built by g++ 13; members.dll and members.pdb: by MSVC 14.50
# (cl.exe, x64) under Wine with msvc-wine, without the C runtime. MSVC needs
# its bin/x64 on PATH and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/int_members (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -g -O2 -fPIC -fvisibility=hidden -fno-tree-vectorize -shared -nostdlib \
    -Wl,--build-id=none -o members.so members.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP members.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
    /Brepro /PDB:members.pdb /PDBALTPATH:members.pdb /OUT:members.dll members.obj
rm -f members.obj members.lib members.exp
