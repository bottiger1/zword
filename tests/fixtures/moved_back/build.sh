#!/bin/bash
# Build the images: cl from a VS 2022 toolset in the environment, g++ 14.
set -e
cd "$(dirname "$0")"
work=$(mktemp -d)
for level in O1 O2; do
    cl /nologo /c "/$level" /GS- /Brepro /TP "/Fo$work/$level.obj" moved.cpp
    link /nologo /DLL /NOENTRY /NODEFAULTLIB /INCREMENTAL:NO /Brepro \
        "/OUT:moved_${level,,}.dll" "$work/$level.obj"
done
g++-14 -O2 -fPIC -fno-asynchronous-unwind-tables -shared -nostdlib -s -o moved.so moved.cpp
rm -f moved_o1.lib moved_o1.exp moved_o2.lib moved_o2.exp
rm -r "$work"
