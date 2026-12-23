#!/bin/sh
# num.so and fixed.elf (an executable at a fixed address): num.cpp built by g++ 13; num.dll, fixed.dll: by MSVC 14.50
# (cl.exe, x64) under Wine with msvc-wine, without the C runtime. MSVC needs
# its bin/x64 on PATH and WINEPREFIX set.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
g++-13 -O2 -fPIC -shared -nostdlib -Wl,--build-id=none -o num.so num.cpp
g++-13 -O2 -DFIXED -fno-pie -no-pie -nostdlib -Wl,--build-id=none,-e,added,-E \
    -o fixed.elf num.cpp
for name in num fixed; do
    define=
    base=0x10000
    kind=/DYNAMICBASE
    if [ $name = fixed ]; then
        define=/DFIXED
        base=0x400000
        kind=/FIXED
    fi
    cl /nologo /c /O2 /GS- /Brepro $define /Fo$name.obj num.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:NOICF /OPT:NOREF \
        /Brepro /BASE:$base /HIGHENTROPYVA:NO $kind /OUT:$name.dll $name.obj
done
rm -f num.obj num.lib num.exp fixed.obj fixed.lib fixed.exp
