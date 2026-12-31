#!/bin/sh
# passed_classes.dll and .pdb, with cl 19 (x64).
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /GS- /Gy- /Zi /LD passed_classes.cpp /Fdvc.pdb /Fepassed_classes.dll \
    /link /DEBUG /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF /PDBALTPATH:passed_classes.pdb
rm -f passed_classes.obj passed_classes.lib passed_classes.exp passed_classes.ilk vc.pdb
