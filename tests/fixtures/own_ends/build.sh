#!/bin/sh
# Builds the images of own_ends. MSVC 14.50 (cl.exe 19.50.35741, x64) runs
# under Wine with msvc-wine; needs GCC 14 as well. The
# libraries of own.c are only linked against.
set -e
cd "$(dirname "$0")"
cl /nologo /O2 /LD /MD own.c /Fe:own.dll
cl /nologo /O2 /LD /MD /Brepro calls.c own.lib /Fe:calls.dll /link /Brepro
gcc-14 -O2 -fno-builtin -shared -fPIC -o libown.so own.c
gcc-14 -O2 -fno-builtin -shared -fPIC -fvisibility=hidden -o calls.so calls.c -L. -lown
gcc-14 -O2 -fno-builtin -shared -fPIC -fvisibility=hidden -o plug.so plug.c
rm -f ./*.obj ./*.lib ./*.exp own.dll libown.so
