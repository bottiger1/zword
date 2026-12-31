#!/bin/sh
# returned_records_o1.so and _o2.so from returned_records.cpp, lanes_o1.so and
# _o2.so from lanes.cpp, with GCC 13.
set -eu
cd "$(dirname "$0")"
for o in 1 2; do
    g++-13 -O$o -g -fdebug-prefix-map="$PWD"=. -fPIC -shared \
        -o returned_records_o$o.so returned_records.cpp
    g++-13 -std=c++20 -msse3 -O$o -g -fdebug-prefix-map="$PWD"=. -w -fPIC \
        -shared -o lanes_o$o.so lanes.cpp
done
