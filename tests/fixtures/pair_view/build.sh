#!/bin/bash
# Builds the pairs (a: old, b: new) from view.cpp with GCC 13, GCC 14 (x86-64)
# and MSVC (x64). CL is the wrapper that runs cl.
set -e
for g in 13 14; do
  g++-$g -O2 -fPIC -shared -o gcc${g}_a.so view.cpp
  g++-$g -O2 -fPIC -shared -DNEW -o gcc${g}_b.so view.cpp
done
CL=${CL:-cl}
$CL /nologo /O2 /GS- /LD view.cpp /Fe:msvc_a.dll
$CL /nologo /O2 /GS- /LD /DNEW view.cpp /Fe:msvc_b.dll
rm -f *.obj *.exp *.lib
# proof.cpp the same way; proof_stripped_* are GCC 13's without symbols.
for g in 13 14; do
  g++-$g -O2 -fPIC -shared -o proof_gcc${g}_a.so proof.cpp
  g++-$g -O2 -fPIC -shared -DNEW -o proof_gcc${g}_b.so proof.cpp
done
for side in a b; do strip -o proof_stripped_$side.so proof_gcc13_$side.so; done
$CL /nologo /O2 /GS- /LD proof.cpp /Fe:proof_msvc_a.dll
$CL /nologo /O2 /GS- /LD /DNEW proof.cpp /Fe:proof_msvc_b.dll
rm -f *.obj *.exp *.lib
