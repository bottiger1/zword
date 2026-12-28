#!/bin/sh
# pages.dll, pages.pdb: pages.cpp built by MSVC 14.50 (cl.exe, x64) under Wine with
# msvc-wine, without the C runtime. MSVC needs its bin/x64 on PATH and WINEPREFIX
# set. Run from a copy of this directory at /tmp/zword-fixtures/shown_pages (the
# PDB records the path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O1 /GS- /GR- /Z7 /Brepro /TP pages.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
    /OPT:NOICF /OPT:NOREF /Brepro /PDB:pages.pdb /PDBALTPATH:pages.pdb /OUT:pages.dll pages.obj
