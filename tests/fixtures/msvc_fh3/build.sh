#!/bin/sh
# fh3.dll: fh3.cpp built by MSVC 14.50 (cl.exe 19.50.35741, x64) under
# Wine with msvc-wine, with the FH3 tables (`/d2FH4-`), no PDB.
# Run with MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /O2 /EHs /MD /LD /d2FH4- /Brepro fh3.cpp /Fe:fh3.dll /link /Brepro
rm -f fh3.obj fh3.lib fh3.exp
