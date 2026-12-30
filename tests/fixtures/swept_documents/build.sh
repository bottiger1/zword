#!/bin/sh
# Build the old and the new image of swept_documents.cpp: ELF shared objects
# and programs at a fixed address (g++ 13), and DLLs (MSVC, `cl` and `link` in
# the path).
set -eu
cd "$(dirname "$0")"
for side in old new; do
    define=
    [ $side = old ] || define=NEWER
    flags="-O2 -nostdlib -fno-exceptions -fcf-protection=none -fno-stack-protector -fno-asynchronous-unwind-tables -Wl,--build-id=none"
    g++-13 $flags ${define:+-D$define} -fPIC -shared -Wl,-Bsymbolic -o $side.so swept_documents.cpp
    g++-13 $flags ${define:+-D$define} -no-pie -e all -o $side.elf swept_documents.cpp
    cl /nologo /c /O2 /GS- ${define:+/D$define} /Fo$side.obj swept_documents.cpp
    link /nologo /dll /noentry /nodefaultlib /Brepro /out:$side.dll $side.obj
    rm -f "$side.obj" "$side.lib" "$side.exp"
done
