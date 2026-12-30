#!/bin/sh
# Build choice_o1.dll and its PDB from choice.cpp: MSVC cl.exe (x64, under Wine
# with msvc-wine), its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
cl /nologo /O1 /Zi /LD /GS- /GR- /Brepro choice.cpp /Fe:choice_o1.dll \
    /Fd:choice_types.pdb /link /DEBUG /PDB:choice_o1.pdb \
    /PDBALTPATH:choice_o1.pdb /Brepro /NOENTRY /NODEFAULTLIB \
    /INCREMENTAL:NO /OPT:NOICF /OPT:REF
rm -f choice.obj choice_types.pdb choice_o1.lib choice_o1.exp
