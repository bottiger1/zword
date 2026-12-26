#!/bin/sh
# Rebuilds the fixture. Needs g++-13, and cl.exe of MSVC 14.50 (x64) in PATH.
set -e
g++-13 -std=c++14 -O2 -fPIC -shared -nostdlib -fvisibility=hidden -fno-stack-protector -maccumulate-outgoing-args \
  -fcf-protection=none -fno-asynchronous-unwind-tables -fno-rtti -s -Wl,--build-id=none,-Bsymbolic,--unresolved-symbols=ignore-all \
  -o surplus.so surplus.cpp
cl /nologo /O2 /GS- /GR- /LD /Brepro surplus.cpp /Fe:surplus.dll /link /Brepro /NOENTRY /NODEFAULTLIB \
  /INCREMENTAL:NO /OPT:REF /OPT:NOICF /FORCE:UNRESOLVED
rm -f surplus.obj surplus.lib surplus.exp
