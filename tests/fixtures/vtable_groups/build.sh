#!/bin/sh
# Builds groups.so, shaped.so, fakehdr.so, fakehdr-icf.so, lasthdr.so,
# podbase.so, fakebase.so, fakebase-chain.so, fakebase-tilist.so,
# fakebase-fold.so and fakebase-tilist-symbols.so (fakebase-tilist.so
# before stripping) (x86-64 ELF: g++ 13.3, -O2 -fPIC, hidden visibility,
# -ffunction-sections -fdata-sections, stripped; gold with --icf=all, but
# the default linker for fakehdr.so and the fakebase builds other than
# fakebase-fold.so) from groups.cpp, shaped.cpp, fakehdr.cpp, lasthdr.cpp,
# podbase.cpp and fakebase.cpp. Usage: build.sh [outdir].
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
build() { # name source [options]
    name=$1 source=$2
    shift 2
    (cd "$here" && g++ -O2 -fPIC -shared -fvisibility=hidden -ffunction-sections -fdata-sections \
        -fno-exceptions -fno-devirtualize-speculatively "$@" \
        -Wl,-soname,$name.so -o "$tmp/$name.so" $source.cpp)
    strip -o "$out/$name.so" "$tmp/$name.so"
}
for name in groups shaped; do
    build $name $name -fuse-ld=gold -Wl,--icf=all
done
build fakehdr fakehdr
build fakehdr-icf fakehdr -fuse-ld=gold -Wl,--icf=all
build lasthdr lasthdr -fuse-ld=gold -Wl,--icf=all
build podbase podbase -fuse-ld=gold -Wl,--icf=all
build fakebase fakebase
build fakebase-chain fakebase -DCHAIN
build fakebase-tilist fakebase -DTILIST
cp "$tmp/fakebase-tilist.so" "$out/fakebase-tilist-symbols.so"
build fakebase-fold fakebase -DFOLD -fuse-ld=gold -Wl,--icf=all
