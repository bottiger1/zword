#!/bin/sh
# temps.dll, temps.pdb: temps.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; temps.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_temps (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
# The linker would go on from an old PDB.
rm -f *.pdb
g++-13 -O2 -g -fPIC -fvisibility=hidden -shared -nostdlib -fno-exceptions -fno-stack-protector -o temps.so temps.cpp
cl /nologo /c /O2 /GS- /GR /Z7 /Brepro /TP temps.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:temps.pdb /PDBALTPATH:temps.pdb /OUT:temps.dll temps.obj
rm -f temps.obj temps.lib temps.exp
