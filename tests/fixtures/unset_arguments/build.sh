#!/bin/sh
# Builds unset.cpp with MSVC 14.50 (cl.exe, x64) under Wine with msvc-wine,
# without the C runtime: unset_o1.dll and unset_o2.dll (/O1, /O2), and
# folded.dll (/O2), in which the linker merged equal functions. MSVC needs its
# bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
build() {
    cl /nologo /c /O$2 /GS- /GR- /Brepro /TP unset.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOREF /OPT:$3 \
        /Brepro /OUT:$1.dll unset.obj
    rm -f unset.obj $1.lib $1.exp
}
build unset_o1 1 NOICF
build unset_o2 2 NOICF
build folded 2 ICF
