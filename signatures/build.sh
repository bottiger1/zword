#!/bin/sh
# Build the library signature sets zword ships (signatures/*.zls.gz).
#
# usage: signatures/build.sh <zword>
#
# Sources: the runtimes zig 0.17.1 bundles and builds when it links for a
# target (musl, LLVM libc++ and libc++abi, zig's compiler_rt and its own C
# library functions, zigc), and zlib
# 1.3.1 compiled here with zig cc. Each archive is the one zig itself links
# into x86-64 Linux and Windows (MinGW ABI) programs, so the sets name that
# code in binaries built the same way. Needs zig 0.17.1, curl (or a zlib
# tarball in the work directory), sha256sum, gawk and gzip. Licences:
# licenses/signatures/.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
zword=$1
# zig's archives name their members by path in its cache, and some of its
# objects hold paths of the cache too: the archives, and so the source
# digests the sets record, are the same in every build only in this one
# directory.
work=/tmp/zword-signatures
rm -rf "$work"
mkdir -p "$work"
zig_version=$(zig version)
[ "$zig_version" = 0.17.1 ] || { echo "zig 0.17.1 is required, not $zig_version" >&2; exit 1; }
zlib_version=1.3.1
zlib_sha256=9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23

printf 'int main(void) { return 0; }\n' > "$work/c.c"
printf '#include <string>\nint main(int c, char **v) { std::string s(v[0]); return (int)s.size() + c; }\n' > "$work/cpp.cpp"

# Link once for a target with a private cache; zig builds its runtimes there.
link() { # <target> <driver> <source> <extra flags>
    cache="$work/cache-$1-$2"
    ZIG_GLOBAL_CACHE_DIR="$cache" ZIG_LOCAL_CACHE_DIR="$cache" \
        zig "$2" -target "$1" -O2 $4 "$work/$3" -o "$work/out-$1-$2"
}
# The one archive of that name the cache holds.
archive() { # <target> <driver> <file name>
    found=$(find "$work/cache-$1-$2" -name "$3" -type f)
    [ "$(printf '%s\n' "$found" | grep -c .)" = 1 ] || { echo "expected one $3 for $1: $found" >&2; exit 1; }
    printf '%s\n' "$found"
}
# Build a set and compress it without a time stamp. The set names its
# source by what it is (not its path in the work directory), keeps each
# member's file name only, and records the SHA-256 of the archive it was
# built from, which this script rebuilds the same in its work directory.
set_of() { # <archive> <set name> <version> <output stem> <source label>
    "$zword" libsig-build "$1" --name "$2" --set-version "$3" --output "$work/$4.zls" > "$work/$4.json"
    gawk -v label="$5" 'BEGIN { FS = OFS = "\t" }
        $1 == "set" { for (i = 2; i <= NF; i++) {
            if ($i ~ /^source=/) $i = "source=" label } }
        $1 == "f" {
            sub(/.*\//, "", $9)
            # zig defines a COFF weak symbol NAME as .weak.NAME.default.
            $2 = gensub(/^\.weak\.(.*)\.default$/, "\\1", 1, $2)
            $7 = gensub(/(^|,)\.weak\.([^,]*)\.default/, "\\1\\2", "g", $7)
            if (NF >= 10) $10 = gensub(/(^|:|;|=)\.weak\.([^:;,=]*)\.default/, "\\1\\2", "g", $10)
            # Names zig gives anonymous constants change from build to build.
            gsub(/__anon_[0-9]+/, "__anon", $8)
            if (NF >= 10) gsub(/__anon_[0-9]+/, "__anon", $10) }
        $1 == "d" {
            $2 = gensub(/^\.weak\.(.*)\.default$/, "\\1", 1, $2)
            gsub(/__anon_[0-9]+/, "__anon", $2)
            # The names pointers in the data address, likewise.
            $3 = gensub(/=\.weak\.([^,=]*)\.default/, "=\\1", "g", $3)
            gsub(/__anon_[0-9]+/, "__anon", $3) }
        { print }' "$work/$4.zls" | gzip -n -9 > "$here/$4.zls.gz"
}

link x86_64-linux-musl cc c.c -static
link x86_64-linux-gnu c++ cpp.cpp ""
link x86_64-windows-gnu c++ cpp.cpp ""

# Linux archives are lib<name>.a, the MinGW ABI ones <name>.lib.
musl=$(archive x86_64-linux-musl cc libc.a)
set_of "$musl" musl "zig $zig_version" musl-x86_64-linux "zig-$zig_version/x86_64-linux-musl/libc.a"
set_of "$(archive x86_64-linux-musl cc libzigc.a)" zigc "zig $zig_version" zigc-x86_64-linux \
    "zig-$zig_version/x86_64-linux-musl/libzigc.a"
set_of "$(archive x86_64-windows-gnu c++ zigc.lib)" zigc "zig $zig_version" zigc-x86_64-windows \
    "zig-$zig_version/x86_64-windows-gnu/zigc.lib"
for target in x86_64-linux-gnu x86_64-windows-gnu; do
    case $target in
        *linux*) short=x86_64-linux; prefix=lib; suffix=.a ;;
        *) short=x86_64-windows; prefix=; suffix=.lib ;;
    esac
    # LLVM 22.1.8: zig's lib/libcxx/include/__config defines _LIBCPP_VERSION 220108.
    for lib in c++ c++abi; do
        set_of "$(archive $target c++ $prefix$lib$suffix)" "lib$lib" "22.1.8 (zig $zig_version)" \
            "lib$lib-$short" "zig-$zig_version/$target/$prefix$lib$suffix"
    done
    set_of "$(archive $target c++ ${prefix}compiler_rt$suffix)" compiler_rt "zig $zig_version" \
        "compiler_rt-$short" "zig-$zig_version/$target/${prefix}compiler_rt$suffix"
done

tarball="$work/zlib-$zlib_version.tar.gz"
[ -f "$tarball" ] || curl -fsSL -o "$tarball" "https://zlib.net/fossils/zlib-$zlib_version.tar.gz"
echo "$zlib_sha256  $tarball" | sha256sum -c - > /dev/null
rm -rf "$work/zlib-$zlib_version"
tar -C "$work" -xzf "$tarball"
for target in x86_64-linux-gnu x86_64-windows-gnu; do
    short=$(echo "$target" | sed 's/-gnu$//')
    # The definitions zlib's configure (Linux) and win32/Makefile.gcc (MinGW) use.
    case $target in
        *linux*) defines="-D_LARGEFILE64_SOURCE=1 -DHAVE_HIDDEN -DHAVE_UNISTD_H -DHAVE_STDARG_H" ;;
        *) defines= ;;
    esac
    objects="$work/zlib-$target"
    rm -rf "$objects"; mkdir -p "$objects"
    for file in adler32 compress crc32 deflate gzclose gzlib gzread gzwrite infback inffast \
        inflate inftrees trees uncompr zutil; do
        ZIG_GLOBAL_CACHE_DIR="$work/cache-zlib" ZIG_LOCAL_CACHE_DIR="$work/cache-zlib" \
            zig cc -target "$target" -O2 $defines -c "$work/zlib-$zlib_version/$file.c" \
            -o "$objects/$file.o"
    done
    (cd "$objects" && zig ar rcs libz.a adler32.o compress.o crc32.o deflate.o gzclose.o gzlib.o \
        gzread.o gzwrite.o infback.o inffast.o inflate.o inftrees.o trees.o uncompr.o zutil.o)
    set_of "$objects/libz.a" zlib "$zlib_version (zig cc $zig_version -O2)" "zlib-$short" \
        "zlib-$zlib_version/$target/libz.a"
done
ls -l "$here"/*.zls.gz
