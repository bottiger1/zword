#!/bin/sh
# Rebuilds the fixture. Needs g++-13, and cl.exe and link.exe of MSVC 14.50 (x64) in PATH.
# Without its SSA optimizer cl.exe leaves these comparisons in, as releases before it did.
set -e
g++-13 -std=c++14 -O0 -fPIC -shared -nostdlib -fvisibility=hidden -fno-stack-protector \
  -fcf-protection=none -fno-asynchronous-unwind-tables -Wl,--build-id=none -s -o widths_o0.so widths.cpp
g++-13 -std=c++14 -w -O2 -fPIC -shared -nostdlib -fvisibility=hidden -fno-stack-protector \
  -fcf-protection=none -fno-asynchronous-unwind-tables -Wl,--build-id=none -s -o widths_o2.so widths.cpp
cl /nologo /c /O2 /d2SSAOptimizer- /GS- /Brepro widths.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /OPT:NOICF /Brepro /OUT:widths_o2.dll widths.obj
rm -f widths.obj widths_o2.lib widths_o2.exp
g++-13 -std=c++14 -w -O1 -fPIC -shared -nostdlib -fvisibility=hidden -fno-stack-protector \
  -fcf-protection=none -fno-asynchronous-unwind-tables -Wl,--build-id=none -s -o places_o1.so places.cpp
cl /nologo /c /O2 /d2SSAOptimizer- /GS- /Brepro places.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /OPT:NOICF /Brepro /OUT:places_o2.dll places.obj
rm -f places.obj places_o2.lib places_o2.exp
g++-13 -std=c++14 -w -O1 -fPIC -shared -nostdlib -fvisibility=hidden -fstack-protector \
  -fcf-protection=none -fno-asynchronous-unwind-tables -Wl,--build-id=none -s -o asides_o1.so asides.cpp
cl /nologo /c /O2 /d2SSAOptimizer- /GS /Brepro asides.cpp
link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /OPT:REF /OPT:NOICF /Brepro /OUT:asides_o2.dll asides.obj
rm -f asides.obj asides_o2.lib asides_o2.exp
