#!/bin/sh
# The two releases of carry.c, siblings.cpp, swaps.cpp and
# likely.cpp, by gcc 14 and by MSVC.
set -e
cd "$(dirname "$0")"
gcc-14 -O2 -fPIC -shared -nostdlib -o carry_old.so carry.c
gcc-14 -O2 -fPIC -shared -nostdlib -DNEXT -o carry_new.so carry.c
# The first with debug information.
gcc-14 -O2 -fPIC -shared -nostdlib -g -ffile-prefix-map="$PWD"=. -o carry_debug.so carry.c
g++-14 -O2 -fPIC -shared -nostartfiles -o siblings_old.so siblings.cpp
g++-14 -O2 -fPIC -shared -nostartfiles -DNEXT -o siblings_new.so siblings.cpp
g++-14 -O2 -fPIC -shared -nostartfiles -o swaps_old.so swaps.cpp
g++-14 -O2 -fPIC -shared -nostartfiles -DNEXT -o swaps_new.so swaps.cpp
g++-14 -O2 -fPIC -shared -nostartfiles -o likely_old.so likely.cpp
g++-14 -O2 -fPIC -shared -nostartfiles -DNEXT -o likely_new.so likely.cpp
# Where cl is (without folding, which would leave one of each two twins):
#   cl /nologo /O2 /GS- /LD /Fe:carry_old.dll carry.c /link /NOENTRY /NODEFAULTLIB /OPT:NOICF
#   cl /nologo /O2 /GS- /LD /DNEXT /Fe:carry_new.dll carry.c /link /NOENTRY /NODEFAULTLIB /OPT:NOICF
#   cl /nologo /O2 /GS- /MT /LD /Fe:siblings_old.dll siblings.cpp /link /NOENTRY /OPT:REF /OPT:NOICF libucrt.lib libvcruntime.lib kernel32.lib
#   cl /nologo /O2 /GS- /MT /LD /DNEXT /Fe:siblings_new.dll siblings.cpp /link /NOENTRY /OPT:REF /OPT:NOICF libucrt.lib libvcruntime.lib kernel32.lib
#   cl /nologo /O2 /GS- /MT /LD /Fe:swaps_old.dll swaps.cpp /link /NOENTRY /OPT:REF /OPT:NOICF libucrt.lib libvcruntime.lib kernel32.lib
#   cl /nologo /O2 /GS- /MT /LD /DNEXT /Fe:swaps_new.dll swaps.cpp /link /NOENTRY /OPT:REF /OPT:NOICF libucrt.lib libvcruntime.lib kernel32.lib
#   cl /nologo /O2 /GS- /LD /Fe:likely_old.dll likely.cpp /link /NOENTRY /NODEFAULTLIB /OPT:NOICF
#   cl /nologo /O2 /GS- /LD /DNEXT /Fe:likely_new.dll likely.cpp /link /NOENTRY /NODEFAULTLIB /OPT:NOICF
