#!/bin/sh
# Builds the images from shown.cpp, left.cpp and slots.cpp. build.sh gcc: g++ 13 for x86-64 System V.
# build.sh msvc: MSVC (cl.exe, x64) under Wine. Run in this directory.
set -eu
case "$1" in
gcc)
    for level in 1 2; do
        g++-13 -O$level -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
            -fno-stack-protector -fcf-protection=none -fvisibility=hidden \
            -Wl,--build-id=none -Wl,-Bsymbolic \
            -o shown-o$level.so shown.cpp
        g++-13 -O$level -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
            -fno-stack-protector -fcf-protection=none -fvisibility=hidden \
            -Wl,--build-id=none -Wl,-Bsymbolic \
            -o left-o$level.so left.cpp
    done
    ;;
msvc)
    for level in 1 2; do
        cl /nologo /c /O$level /GR- /GS- /Brepro shown.cpp
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF /INCREMENTAL:NO /Brepro \
            /OUT:shown-o$level.dll shown.obj
        cl /nologo /c /O$level /GR- /GS- /Brepro left.cpp
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF /INCREMENTAL:NO /Brepro \
            /OUT:left-o$level.dll left.obj
        rm -f shown.obj shown-o$level.lib shown-o$level.exp left.obj left-o$level.lib left-o$level.exp
        cl /nologo /c /Zi /O$level /GR- /GS- /Brepro /Fdslots.compiler.pdb slots.cpp
        link /nologo /DLL /NOENTRY /NODEFAULTLIB /OPT:REF /OPT:NOICF /INCREMENTAL:NO /Brepro \
            /DEBUG:FULL /PDB:slots-o$level.pdb /PDBALTPATH:slots-o$level.pdb \
            /OUT:slots-o$level.dll slots.obj
        rm -f slots.obj slots.compiler.pdb slots-o$level.lib slots-o$level.exp
    done
    ;;
esac
