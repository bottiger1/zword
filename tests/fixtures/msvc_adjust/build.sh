#!/bin/sh
# adjust.dll and adjust.pdb: adjust.cpp built by MSVC 14.50 (cl.exe 19.50.35741, x64) under
# Wine with msvc-wine, without the C runtime. Run with MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /c /O2 /GS- /GR- /EHs-c- /Z7 /Brepro adjust.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO /Brepro /PDB:adjust.pdb /PDBALTPATH:adjust.pdb /OUT:adjust.dll adjust.obj
rm -f adjust.obj adjust.lib adjust.exp
