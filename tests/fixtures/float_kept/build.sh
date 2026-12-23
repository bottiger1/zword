#!/bin/sh
# Builds the images of float_kept. MSVC 14.50 (cl.exe 19.50.35741, x64) for
# kept.dll, GCC 13 for kept.so.
set -e
cd "$(dirname "$0")"
cl /nologo /O2 /GL /GS- /LD kept.cpp /Fekept.dll /link /LTCG /NOENTRY /NODEFAULTLIB
g++-13 -O2 -shared -s -nostdlib -fPIC -Wl,--build-id=none kept.cpp -o kept.so
