#!/bin/sh
# given.dll, given.pdb: given.cpp (/Z7) and bare.cpp (no debug information)
# built by MSVC 14.50 (cl.exe, x64) under Wine with msvc-wine, without the C
# runtime; given.so: by g++ 13, given.cpp alone with its DWARF. MSVC needs its
# bin/x64 on PATH and WINEPREFIX set. Run from a copy of this directory at
# /tmp/zword-fixtures/typed_given (the PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
flags="-O2 -fPIC -fno-exceptions -fno-strict-aliasing -fwrapv"
g++-13 $flags -g -c given.cpp
g++-13 $flags -c bare.cpp
g++-13 -shared -nostdlib -o given.so given.o bare.o
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP given.cpp
cl /nologo /c /O2 /GS- /Brepro /TP bare.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:given.pdb /PDBALTPATH:given.pdb /OUT:given.dll given.obj bare.obj
rm -f given.obj bare.obj given.o bare.o given.lib given.exp
