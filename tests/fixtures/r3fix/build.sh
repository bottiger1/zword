#!/bin/sh
# Rebuild the fixtures of this directory (clang 20.1, GCC 11.4, x86-64 Linux).
set -eu
cd "$(dirname "$0")"
clang -O1 -fno-builtin -shared -fPIC -o frame_walk.so frame_walk.c frame_walk_up.s
strip frame_walk.so
clang -O2 -shared -fPIC -fvisibility=hidden -o layout_chain.so layout_chain.c
clang++ -O2 -shared -fPIC -o eh_arms.so eh_arms.cpp
g++ -O2 -shared -fPIC -o eh_arms_gcc.so eh_arms.cpp
clang++ -O2 -shared -fPIC -o over.so over.cpp
g++ -O2 -shared -fPIC -o over_gcc.so over.cpp
python3 shared_lsda_gen.py 64 > shared_lsda.s; gcc -shared -nostdlib -Wl,--eh-frame-hdr -o shared_lsda.so shared_lsda.s; rm shared_lsda.s
clang++ -O2 -shared -fPIC -o eh_result.so eh_result.cpp
g++ -O2 -shared -fPIC -o many.so many.cpp
python3 budget_gen.py 800 > budget.cpp; g++ -O1 -shared -fPIC -o budget.so budget.cpp; rm budget.cpp
zig cc -target x86_64-windows-gnu -O1 -g -shared -nostdlib -o pdb_rec.dll pdb_rec.c; rm -f pdb_rec.lib  # zig 0.17.1, writes pdb_rec.pdb
