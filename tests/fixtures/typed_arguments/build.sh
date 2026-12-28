#!/bin/sh
# arguments.dll, arguments.pdb: arguments.cpp and chkstk.asm built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH and WINEPREFIX
# set. Run from a copy of this directory at /tmp/zword-fixtures/typed_arguments (the
# PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /GR- /Z7 /Brepro /TP arguments.cpp
ml64 /nologo /c chkstk.asm
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:arguments.pdb /PDBALTPATH:arguments.pdb /OUT:arguments.dll arguments.obj chkstk.obj
