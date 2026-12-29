#!/bin/sh
# tables_EDIT.so: tables.cpp built by g++ 13.3 (Ubuntu 24.04), one build per
# edit. Run in a copy of this directory.
set -eu
cd "$(dirname "$0")"
for edit in BASE SHIFT VALUE GROW MOVE HANDLER NESTED SUM RUNTIME; do
    name=$(echo $edit | tr A-Z a-z)
    g++ -O2 -fPIC -shared -fno-stack-protector -fcf-protection=none -DEDIT_$edit \
        -Wl,--build-id=none -o tables_$name.so tables.cpp
    if [ $name != base ]; then strip --strip-debug tables_$name.so; fi
done
strip --strip-debug tables_base.so
for edit in ESCAPED BRANCHED; do
    name=$(echo $edit | tr A-Z a-z)
    g++ -O2 -fPIC -shared -fno-stack-protector -fcf-protection=none -D$edit \
        -Wl,--build-id=none -o init_$name.so init.cpp
    strip --strip-debug init_$name.so
done
for edit in PLAIN NUMBER TEXT MOVED; do
    name=$(echo $edit | tr A-Z a-z)
    g++ -O2 -fPIC -shared -fno-stack-protector -fcf-protection=none -D$edit \
        -Wl,--build-id=none -o short_$name.so short.cpp
    strip -o short_${name}_stripped.so short_$name.so
    strip --strip-debug short_$name.so
done
for edit in 0 1; do
    g++ -O2 -fPIC -shared -fno-stack-protector -fcf-protection=none -DEDIT=$edit \
        -Wl,--build-id=none -o known_$edit.so known.cpp
    strip --strip-debug known_$edit.so
done
for edit in 0 1; do
    g++ -O2 -fPIC -shared -fno-stack-protector -fcf-protection=none -DEDIT=$edit \
        -Wl,--build-id=none -o hidden_$edit.so hidden.cpp
    strip --strip-debug hidden_$edit.so
done
g++ -O2 -fPIC -shared -fno-stack-protector -fcf-protection=none -DEDIT=0 -DRESOLVER \
    -Wl,--build-id=none -o hidden_resolver.so hidden.cpp
strip --strip-debug hidden_resolver.so
g++ -O2 -fPIC -shared -fno-stack-protector -fcf-protection=none -DEDIT=0 -DRESOLVER -DEXPORTED \
    -Wl,--build-id=none -o hidden_exported.so hidden.cpp
strip --strip-debug hidden_exported.so
g++ -O2 -fPIC -shared -fno-stack-protector -fcf-protection=none \
    -Wl,--build-id=none -o given.so given.cpp
strip --strip-debug given.so
