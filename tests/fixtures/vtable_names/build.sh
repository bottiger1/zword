#!/bin/sh
# Builds the images of vtable_names. MSVC 14.50 (cl.exe 19.50.35741, x64)
# runs under Wine with msvc-wine; needs GCC 14 and MinGW GCC 13 as well.
set -e
cd "$(dirname "$0")"
MSVC="cl /nologo /O2 /EHs /GS- /MD /LD /Brepro vtables.cpp other.cpp"
$MSVC /Fe:vtables.dll /link /Brepro
$MSVC /GR- /Fe:vtables_nortti.dll /link /Brepro
x86_64-w64-mingw32-g++ -O2 -shared -s -Wl,--no-insert-timestamp -o vtables_mingw.dll vtables.cpp other.cpp
GCC="g++-14 -O2 -shared -fPIC -fvisibility=hidden -s vtables.cpp other.cpp"
$GCC -o vtables.so
$GCC -fno-rtti -o vtables_nortti.so
g++-14 -O2 -shared -fPIC -fvisibility=hidden -s -o proofs.so proofs.cpp note.cpp
g++-14 -O2 -shared -fPIC -fvisibility=hidden -s -o rows.so rows.cpp note.cpp
g++-14 -O2 -shared -fPIC -fvisibility=hidden -s -o registry.so registry.cpp registry_dog.cpp
g++-14 -O2 -shared -fPIC -fvisibility=hidden -o registry_symbols.so registry.cpp registry_dog.cpp
rm -f ./*.obj ./*.lib ./*.exp
