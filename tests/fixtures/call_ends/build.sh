#!/bin/sh
# Builds the images of call_ends. MSVC 14.50 (cl.exe 19.50.35741, x64) runs
# under Wine with msvc-wine; needs GCC 14 and MinGW GCC 13 as well.
set -e
cd "$(dirname "$0")"
MSVC="cl /nologo /O2 /EHs /LD /Brepro callers.cpp callees.cpp kernel32.lib"
$MSVC /MT /Fe:ends_mt.dll /link /Brepro
$MSVC /MD /Fe:ends_md.dll /link /Brepro
x86_64-w64-mingw32-g++ -O2 -shared -s -Wl,--no-insert-timestamp -o ends_mingw.dll callers.cpp callees.cpp
g++-14 -O2 -shared -fPIC -fvisibility=hidden -s -o ends.so callers.cpp callees.cpp
rm -f ./*.obj ./*.lib ./*.exp
