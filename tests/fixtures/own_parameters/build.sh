#!/bin/sh
# Build the fixtures of this directory from own.cpp and members.cpp:
# - own_gcc.so, members_gcc.so (g++ 13, -O2, symbols kept; the second with
#   type information) with `./build.sh gcc`;
# - own.dll, members.dll and members_plain.dll (MSVC cl.exe /O2, x64, under
#   Wine with msvc-wine, no PDB; only members.dll with type information) with
#   `./build.sh msvc`, MSVC's bin/x64 on PATH and WINEPREFIX set.
set -eu
cd "$(dirname "$0")"
case "$1" in
gcc)
    g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-rtti \
        -fno-stack-protector -fcf-protection=none -Wl,-Bsymbolic \
        -Wl,--build-id=none -o own_gcc.so own.cpp
    g++-13 -O2 -fPIC -shared -nostdlib -fno-exceptions \
        -fno-stack-protector -fcf-protection=none -Wl,-Bsymbolic \
        -Wl,--build-id=none -o members_gcc.so members.cpp
    ;;
msvc)
    cl /nologo /O2 /GS- /GR- /LD /Zl /Brepro own.cpp /Fe:own.dll \
        /link /Brepro /NOENTRY
    cl /nologo /O2 /GS- /GR /LD /Zl /Brepro members.cpp /Fe:members.dll \
        /link /Brepro /NOENTRY
    cl /nologo /O2 /GS- /GR- /LD /Zl /Brepro members.cpp /Fe:members_plain.dll \
        /link /Brepro /NOENTRY
    rm -f own.obj own.lib own.exp members*.obj members*.lib members*.exp
    ;;
esac
