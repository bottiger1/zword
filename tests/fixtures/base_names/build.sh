#!/bin/sh
# names.so, calls.so, folded.so and apart.so from their sources (g++ 13.3, x86-64), with
# their type information and without their symbols. The addresses in the tests
# are those `nm -C` gives before the strip. In folded.so gold folds the two
# functions `area`, in apart.so `light` and `push`.
set -eu
cd "$(dirname "$0")"
build() {
    name=$1
    shift
    "${CXX:-g++}" -O2 -fPIC -shared -nostdlib -fno-exceptions -fno-stack-protector \
        -fcf-protection=none -fvisibility=hidden -Wl,--build-id=none "$@" -o $name.so $name.cpp
    nm -C $name.so | grep -E 'sides|cost|legs|count|area|measure|light|push|vtable for (Shape|Tool|Cheap|Pet)'
    strip $name.so
}
build names
build calls
build folded -ffunction-sections -fno-ipa-icf -fuse-ld=gold -Wl,--icf=all
build apart -ffunction-sections -fno-ipa-icf -fuse-ld=gold -Wl,--icf=all
