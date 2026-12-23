#!/bin/sh
# Builds the libraries of tests/bindiff_releases.rs with gcc.
set -eu
cd "$(dirname "$0")"
CC="${CC:-gcc}"
link="-shared -fPIC -fno-stack-protector -fcf-protection=none -nostdlib -Wl,--build-id=none -Wl,-z,separate-code -Wl,-z,max-page-size=4096"
# A compiler's choices alone tell A from B, and B from C: the frame pointer.
$CC -O1 -DLEVEL=0 $link there.c -o there_A.so
$CC -O2 -DLEVEL=1 $link there.c -o there_B.so
$CC -O2 -DLEVEL=2 -fno-omit-frame-pointer $link there.c -o there_C.so
strip -s there_C.so -o there_C_stripped.so

CXX="${CXX:-g++}"
for level in 0 1 2; do
    $CXX -O2 -shared -fPIC -Wl,--build-id=none -s -DLEVEL=$level kinds.cpp -o kinds_$level.so
    $CC -O2 -DLEVEL=$level $link -s proven.c -o proven_$level.so
    $CC -O2 -DLEVEL=$level $link -s state.c -o state_$level.so
done
for level in 1 2; do
    $CXX -O2 -shared -fPIC -Wl,--build-id=none -DLEVEL=$level library.cpp -o library_$level.so
    $CC -O2 -DLEVEL=$level $link -s exports.c -o exports_$level.so
done
# With MSVC's cl on the path: its handlers are functions of their own.
if command -v cl > /dev/null; then
    for level in 0 1 2; do
        cl /nologo /O2 /EHsc /MD /LD /w /DLEVEL=$level /Tp kinds.cpp \
            /Fo:kinds.obj /Fe:kinds_$level.dll /link /Brepro
        rm -f kinds.obj kinds_$level.lib kinds_$level.exp
        cl /nologo /O2 /MD /LD /w /DLEVEL=$level /Tc state.c \
            /Fo:state.obj /Fe:state_$level.dll /link /Brepro
        rm -f state.obj state_$level.lib state_$level.exp
    done
    # The linker folds equal functions. The data has names and no sizes.
    for level in 1 2; do
        cl /nologo /O2 /EHsc /MD /LD /w /DLEVEL=$level /Tp names.cpp \
            /Fo:names.obj /Fe:names_$level.dll /link /Brepro /OPT:ICF
        rm -f names.obj names_$level.lib names_$level.exp
        cl /nologo /O2 /EHsc /MD /LD /w /DLEVEL=$level /Tp named_texts.cpp \
            /Fo:names.obj /Fe:named_texts_$level.dll /link /Brepro
        rm -f names.obj named_texts_$level.lib named_texts_$level.exp
        cl /nologo /O2 /EHsc /MD /LD /w /DLEVEL=$level /Tp constants.cpp \
            /Fo:names.obj /Fe:constants_$level.dll /link /Brepro
        rm -f names.obj constants_$level.lib constants_$level.exp
    done
fi
# gcc splits functions that nothing can replace alone.
for level in 1 2; do
    $CXX -O2 $link -DLEVEL=$level slots.cpp -o slots_$level.so
    $CXX -O2 $link -DLEVEL=$level fields.cpp -o fields_$level.so
    $CXX -O2 $link -fno-semantic-interposition -DLEVEL=$level edits.cpp -o edits_$level.so
    strip -s edits_$level.so -o edits_${level}_stripped.so
done
# Data that lies side by side, and functions that gold folds into one.
for level in 1 2; do
    $CXX -O2 $link -DLEVEL=$level exchange.cpp -o exchange_$level.so
    $CXX -O2 $link -DLEVEL=$level inside.cpp -o inside_$level.so
    $CXX -O2 $link -DLEVEL=$level texts.cpp -o texts_$level.so
    $CXX -O2 $link -DLEVEL=$level named_texts.cpp -o named_texts_$level.so
    $CXX -O2 $link -DLEVEL=$level constants.cpp -o constants_$level.so
    strip constants_$level.so -o constants_stripped_$level.so
    $CXX -O2 $link -DLEVEL=$level names.cpp -o names_$level.so
    $CXX -O2 -shared -fPIC -fcf-protection=none -nostdlib -ffunction-sections \
        -fuse-ld=gold -Wl,--icf=all -Wl,-Bsymbolic -Wl,--build-id=none \
        -DLEVEL=$level names.cpp -o names_folded_$level.so
done
# Records of one size in four instances and of another in the fifth.
$CXX -O2 $link sizes.cpp -o sizes.so
