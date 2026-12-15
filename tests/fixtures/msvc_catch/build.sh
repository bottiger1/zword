#!/bin/sh
# catch.dll: catch.cpp built by MSVC 14.50 (cl.exe 19.50.35741, x64) under
# Wine with msvc-wine (`cl /nologo /O2 /EHsc /MD /LD catch.cpp`), no PDB.
# Run with MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cl /nologo /O2 /EHsc /MD /LD catch.cpp /Fe:catch.dll
rm -f catch.obj catch.lib catch.exp
