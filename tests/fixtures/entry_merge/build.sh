#!/bin/sh
# merge.dll: merge.s assembled and linked by zig 0.17.1
# (`zig cc -target x86_64-windows-gnu -shared`).
# sysv.so: sysv.s assembled and linked by zig 0.17.1
# (`zig cc -target x86_64-linux-gnu -shared -s`, stripped so that no build
# path is kept); `emit_line` is left undefined.
# Both are built in this directory (the outputs name their path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
zig cc -target x86_64-windows-gnu -shared -o merge.dll merge.s
rm -f merge.lib merge.pdb
zig cc -target x86_64-linux-gnu -shared -s -o sysv.so sysv.s
