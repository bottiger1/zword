#!/bin/sh
# returned_classes.dll and .pdb, with cl 19 (x64).
set -eu
cd "$(dirname "$0")"
cl /nologo /wd4190 /O2 /GS- /Gy- /Zi /LD returned_classes.cpp /Fdvc.pdb /Fereturned_classes.dll \
    /link /DEBUG /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF /PDBALTPATH:returned_classes.pdb
rm -f returned_classes.obj returned_classes.lib returned_classes.exp returned_classes.ilk vc.pdb
