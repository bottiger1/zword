#!/bin/sh
# Build the fixtures of this directory from left.cpp:
# - left_O0.so and left_O2.so (g++) with `./build.sh gcc`;
# - left_Od.dll, left_O2.dll and left_O2.pdb (MSVC cl.exe, x64, under Wine
#   with msvc-wine, without the C runtime) with `./build.sh msvc`, MSVC's
#   bin/x64 on PATH and WINEPREFIX set. Run from a copy of this directory at
#   /tmp/zword-fixtures/left_values (the PDB records the path).
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    for level in O0 O2; do
        "${CXX:-g++}" -$level -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
            -fno-stack-protector -fcf-protection=none \
            -Wl,--build-id=none -o left_$level.so left.cpp
    done
    ;;
msvc)
    lib /nologo /machine:x64 /def:left.def /out:host.lib
    for level in Od O2; do
        cl /nologo /c /$level /Gy /GS- /GR- /Z7 /Brepro /TP left.cpp
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /DEBUG:FULL /INCREMENTAL:NO \
            /OPT:NOICF /OPT:NOREF /FORCE:UNRESOLVED /Brepro \
            /PDB:left_$level.pdb /PDBALTPATH:left_$level.pdb \
            /OUT:left_$level.dll left.obj host.lib
    done
    rm -f left.obj host.lib host.exp left_*.lib left_*.exp left_Od.pdb
    ;;
esac
