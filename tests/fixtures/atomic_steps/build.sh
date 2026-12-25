#!/bin/sh
# Builds steps.dll with MSVC (x64, cl and link on the path) and steps.so with
# GCC 13.
set -e
cd "$(dirname "$0")"
cl /nologo /O2 /GS- /Brepro /c steps.c /Fosteps.obj
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /OPT:NOICF /Brepro /OUT:steps.dll steps.obj
gcc-13 -O2 -fPIC -fvisibility=hidden -shared -nostdlib -fcf-protection=none -Wl,--build-id=none -o steps.so steps.c
rm -f steps.obj steps.lib steps.exp
