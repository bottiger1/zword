#!/bin/sh
# Builds job.dll and job.pdb from job.cpp: MSVC 14.50 (cl.exe 19.50, x64,
# under Wine with msvc-wine), its bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
cl /nologo /O2 /GS- /GR- /LD /Zi /Brepro job.cpp /Fe:job.dll /link \
    /Brepro /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /PDBALTPATH:job.pdb
rm -f job.obj job.lib job.exp vc140.pdb
