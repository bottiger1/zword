#!/bin/sh
# public.dll, public.pdb: lib.cpp (no debug information) and use.cpp;
# bases.dll, bases.pdb: bases.cpp (none) and bases_use.cpp; built by
# MSVC 14.50 (cl.exe, x64) under Wine with msvc-wine, without the C
# runtime. MSVC needs its bin/x64 on PATH and WINEPREFIX set. Run from a copy
# of this directory at /tmp/zword-fixtures/typed_public (the PDB records the
# path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
# The linker adds to a PDB that is there.
rm -f public.pdb bases.pdb
cl /nologo /c /O2 /Gy /GS- /GR- /Brepro /TP lib.cpp
cl /nologo /c /O2 /Gy /GS- /GR- /Z7 /Brepro /TP use.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:ICF /OPT:NOREF /Brepro /PDB:public.pdb /PDBALTPATH:public.pdb \
    /MAP:public.map /OUT:public.dll lib.obj use.obj
cl /nologo /c /O2 /Gy /GS- /GR- /Brepro /TP bases.cpp
cl /nologo /c /O2 /Gy /GS- /GR- /Z7 /Brepro /Zc:threadSafeInit- /TP bases_use.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:bases.pdb /PDBALTPATH:bases.pdb \
    /MAP:bases.map /OUT:bases.dll bases.obj bases_use.obj
rm -f bases.obj bases_use.obj bases.lib bases.exp
rm -f lib.obj use.obj public.lib public.exp
