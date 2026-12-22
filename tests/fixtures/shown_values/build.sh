#!/bin/sh
# Builds the images of shown_values. MSVC 14.50 (cl.exe 19.50.35741, x64) for
# sel.dll, GCC 14 for sel.so.
set -e
cd "$(dirname "$0")"
cl /nologo /O2 /GS- /LD sel.c /Fesel.dll /link /NOENTRY /NODEFAULTLIB
gcc-14 -O2 -shared -s -nostdlib -fPIC -Wl,--build-id=none sel.c -o sel.so
