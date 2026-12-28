#!/bin/sh
# Compile blend.c into blend.so with gcc and blend.dll with cl (see README.md).
set -eu
cd "$(dirname "$0")"
gcc -O2 -msse4.1 -shared -fPIC -fcf-protection=none -s -Wl,--build-id=none -o blend.so blend.c
cl /nologo /LD /O2 /GS- blend.c /Feblend.dll /link /NOENTRY /NODEFAULTLIB /DEBUG:NONE /Brepro
rm -f blend.obj blend.lib blend.exp
