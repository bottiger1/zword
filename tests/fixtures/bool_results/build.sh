#!/bin/sh
# Builds matches.dll and matches.pdb from matches.cpp: MSVC 14.50 (cl.exe
# 19.50, x64, under Wine with msvc-wine), its bin/x64 on PATH and WINEPREFIX
# set.
set -eu
cd "$(dirname "$0")"
rm -f matches.pdb
cl /nologo /O2 /GS- /GR- /LD /Zi /Brepro matches.cpp /Fe:matches.dll /link \
    /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /PDBALTPATH:matches.pdb
rm -f matches.obj matches.lib matches.exp vc140.pdb
