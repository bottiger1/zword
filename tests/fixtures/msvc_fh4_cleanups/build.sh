#!/bin/sh
# Build cleanups.dll (see README.md) with MSVC 14.50 (cl 19.50.35741) under Wine
# with msvc-wine: FH4 tables, the runtime linked in (`/MT`), no PDB.
set -e
cd "$(dirname "$0")"
cl /nologo /O2 /EHs /MT /LD /GS- /Brepro cleanups.cpp /Fe:cleanups.dll /link /OPT:NOICF /Brepro
rm -f cleanups.obj cleanups.lib cleanups.exp
