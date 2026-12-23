#!/bin/sh
# Compile apart.cpp into apart-gcc.so (g++) and apart-msvc.dll (cl and link,
# in PATH).
set -eu
cd "$(dirname "$0")"
g++ -std=c++17 -O2 -fPIC -shared -nostdlib -fvisibility=hidden \
    -fcf-protection=none -fno-stack-protector -fno-exceptions \
    -fno-asynchronous-unwind-tables -o apart-gcc.so apart.cpp
objcopy --strip-all --wildcard --keep-symbol='_ZTV*' apart-gcc.so
cl /nologo /c /std:c++17 /O2 /GS- /EHs-c- /Brepro /Foapart.obj apart.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /Brepro \
    /OUT:apart-msvc.dll apart.obj
rm -f apart.obj apart-msvc.lib apart-msvc.exp
