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
# numbers.cpp, whose functions have no name in the files; numbers.txt says where
# they are, from the symbols before strip and from the map file:
#   g++-14 -std=c++17 -O2 [-DNEXT] -fPIC -fvisibility=hidden -shared -nostartfiles -o numbers_{old,new}.so numbers.cpp; strip -s
#   cl /nologo /O2 /MD /GS- /LD /std:c++17 [/DNEXT] /Fe:numbers_{old,new}.dll numbers.cpp /link /NOENTRY /OPT:REF /OPT:ICF /MAP msvcrt.lib ucrt.lib vcruntime.lib kernel32.lib
# names.cpp, in six parts:
for build in old new; do
    next=; order="4 5 6"
    [ $build = new ] && next=-DNEXT && order="6 4 5"
    for part in 1 2 3 4 5 6; do
        lto=; [ $part -gt 3 ] && lto=-flto
        g++-14 -std=c++20 -O2 $lto $next -DPART=$part -fPIC -c -o names_$part.o names.cpp
    done
    g++-14 -O2 -flto -fPIC -shared -nostartfiles -o names_$build.so names_{1,2,3}.o $(printf 'names_%s.o ' $order)
    rm names_{1,2,3,4,5,6}.o
done
#   cl /nologo /c /O2 /MD /GS- /std:c++20 /Zc:__cplusplus [/DNEXT] /DPART=1 /Fonames_1.obj names.cpp (to 6)
#   link /nologo /DLL /NOENTRY /OPT:REF /OPT:NOICF /OUT:names_{old,new}.dll names_1.obj .. names_6.obj msvcrt.lib ucrt.lib vcruntime.lib kernel32.lib (in the order above)
# names.txt says where names_old.dll has its static functions, from the map file.
# globals.cpp; globals.txt has its variables and tables, from the symbols before
# strip and from the map files:
for file in "globals_old" "globals_new -DNEXT" "globals_named_old -DNAMED" "globals_named_new -DNAMED -DNEXT"; do
    g++-14 -std=c++17 -O2 -fPIC -fno-devirtualize -shared -nostartfiles -o ${file%% *}.so ${file#"${file%% *}"} globals.cpp
    strip -s ${file%% *}.so
done
#   cl /nologo /O2 /GS- /LD /std:c++17 [/DNAMED] [/DNEXT] /Fe:globals_{,named_}{old,new}.dll globals.cpp /link /NOENTRY /OPT:REF /OPT:NOICF /MAP msvcrt.lib ucrt.lib vcruntime.lib kernel32.lib
