#!/bin/sh
# Build fh3s.dll (see README.md) with MSVC 14.50 (cl 19.50.35741) under Wine
# with msvc-wine: FH3 tables (`/d2FH4-`), the runtime linked in (`/MT`), no PDB.
set -e
cd "$(dirname "$0")"
cl /nologo /O2 /EHs /MT /LD /GS /d2FH4- /Brepro fh3s.cpp /Fe:fh3s.dll /link /Brepro
rm -f fh3s.obj fh3s.lib fh3s.exp
