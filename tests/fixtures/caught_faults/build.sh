#!/bin/sh
# Builds the images of caught_faults. MSVC 14.50 (cl.exe 19.50.35741, x64)
# runs under Wine with msvc-wine; needs GCC 14 as well.
set -e
cd "$(dirname "$0")"
cl /nologo /O2 /EHs /LD /MD /Brepro callers.cpp faults.cpp /Fe:faults.dll /link /Brepro
g++-14 -O2 -fnon-call-exceptions -shared -fPIC -fvisibility=hidden -s -o faults.so callers.cpp faults.cpp
rm -f ./*.obj ./*.lib ./*.exp
