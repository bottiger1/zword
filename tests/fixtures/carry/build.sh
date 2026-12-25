#!/bin/sh
# The two releases of carry.c, by gcc 14 and by MSVC.
set -e
cd "$(dirname "$0")"
gcc-14 -O2 -fPIC -shared -nostdlib -o carry_old.so carry.c
gcc-14 -O2 -fPIC -shared -nostdlib -DNEXT -o carry_new.so carry.c
# Where cl is (without folding, which would leave one of each two twins):
#   cl /nologo /O2 /GS- /LD /Fe:carry_old.dll carry.c /link /NOENTRY /NODEFAULTLIB /OPT:NOICF
#   cl /nologo /O2 /GS- /LD /DNEXT /Fe:carry_new.dll carry.c /link /NOENTRY /NODEFAULTLIB /OPT:NOICF
