#!/bin/sh
# lookalike.dll, lookalike.pdb: lookalike.cpp built by MSVC 14.50 (cl.exe, x64)
# under Wine with msvc-wine, without the C runtime; lookalike.so: by g++ 13 with
# its DWARF. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_lookalike (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -g -fno-builtin -fPIC -shared -nostdlib -fno-exceptions -fno-strict-aliasing -o lookalike.so lookalike.cpp
cl /nologo /c /O2 /GS- /Z7 /Brepro /TP lookalike.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /EXPORT:free /EXPORT:_lseeki64 /EXPORT:puts /EXPORT:realloc /EXPORT:fread \
    /EXPORT:printf /EXPORT:snprintf \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:lookalike.pdb /PDBALTPATH:lookalike.pdb /OUT:lookalike.dll lookalike.obj
rm -f lookalike.obj lookalike.lib lookalike.exp
