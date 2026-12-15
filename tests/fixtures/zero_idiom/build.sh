#!/bin/sh
# zero.dll: zero.s assembled and linked by zig 0.17.1
# (`zig cc -target x86_64-windows-gnu -shared`), built in this directory
# (the debug record names the output path).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
zig cc -target x86_64-windows-gnu -shared -o zero.dll zero.s
rm -f zero.lib zero.pdb
