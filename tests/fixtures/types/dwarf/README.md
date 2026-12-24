# DWARF reader fixtures

Inputs for the tests in `src/types/dwarf.rs`. Built on Ubuntu 24.04 (WSL) with
GCC 13.3.0, clang 18.1.3, ld.lld 18, GNU objcopy 2.42 and llvm-objcopy 18, in a
directory holding `a.c`, `anon_a.cpp`, `anon_b.cpp`, `b.c`, `calls.cpp`,
`common.h`, `copies.c`, `dup_a.cpp`, `dup_b.cpp`, `long.cpp`, `fp16.c`, `p.cpp`, `ranges.c`, `nocall.c`, `ret.cpp`, `scope.cpp`, `tombs.c`, `trivial.cpp`, `zero.c`, `zero_gc.c`, `zero_twin_a.c`, `zero_twin_b.c`, `zero_local_live.c`, `zero_local_dead.c`, `zero_global_live.c`, `zero_global_dead.cpp`, `one/zero_same.c`, `two/zero_same.c`, `one/zero_dir.c`, `two/zero_dir.c`, `zero_api.c`, `cut.c` (written by `cut.py`), `cut_short.c` and
`vec.cpp` (all here).
`--only-keep-debug` files keep the section headers and the debug sections; code
sections are `SHT_NOBITS`. None of the debug sections is compressed.

## Build with neutral paths

Run the commands from the directory containing the fixture sources. Set this
compiler argument to write a neutral compilation path into DWARF.

```sh
map="-ffile-prefix-map=$(pwd -P)=/zword/fixtures/dwarf"
```

The table uses native x86-64 drivers for hosted builds. On Ubuntu ARM64,
use `x86_64-linux-gnu-gcc-13`, `x86_64-linux-gnu-g++-13`, and
`x86_64-linux-gnu-objcopy` for those cases. For hosted Clang C and C++ on ARM64,
use `clang-18` and `clang++-18` and add these target arguments.

```text
--target=x86_64-linux-gnu --ld-path=/usr/bin/x86_64-linux-gnu-ld \
  -isystem /usr/x86_64-linux-gnu/include -L/usr/x86_64-linux-gnu/lib
```

| file | command |
|---|---|
| `c_gcc_dwarf4_O0.elf` | `gcc "$map" -gdwarf-4 -O0 -o c_gcc_dwarf4_O0.elf a.c b.c` |
| `c_gcc_dwarf5_O0.debug` | `gcc "$map" -gdwarf-5 -O0 -o c5.elf a.c b.c && objcopy --only-keep-debug c5.elf c_gcc_dwarf5_O0.debug` |
| `c_gcc_dwarf5_O2.debug` | `gcc "$map" -gdwarf-5 -O2 -o c5o2.elf a.c b.c && objcopy --only-keep-debug c5o2.elf c_gcc_dwarf5_O2.debug` |
| `c_gcc_dwarf5_dwarf64.debug` | `gcc "$map" -gdwarf-5 -gdwarf64 -O0 -o c64.elf a.c b.c && objcopy --only-keep-debug c64.elf c_gcc_dwarf5_dwarf64.debug` |
| `c_gcc_dwarf2_O0.debug` | `gcc "$map" -gdwarf-2 -gstrict-dwarf -O0 -o c2.elf a.c b.c && objcopy --only-keep-debug c2.elf c_gcc_dwarf2_O0.debug` |
| `c_clang_dwarf5_O0.debug` | `clang "$map" -gdwarf-5 -O0 -o cc5.elf a.c b.c && objcopy --only-keep-debug cc5.elf c_clang_dwarf5_O0.debug` |
| `c_clang_aarch64_dwarf5.debug` | `clang-18 --target=aarch64-linux-gnu -ffreestanding -nostdlib -fuse-ld=lld-18 -static "$map" -gdwarf-5 -O0 -Wl,--entry=main -o ca64.elf a.c b.c && llvm-objcopy-18 --only-keep-debug ca64.elf c_clang_aarch64_dwarf5.debug` |
| `c_clang_i386_dwarf3.debug` | `clang-18 --target=i386-linux-gnu -ffreestanding -nostdlib -fuse-ld=lld-18 -static "$map" -gdwarf-3 -O0 -Wl,--entry=main -o c386.elf a.c b.c && llvm-objcopy-18 --only-keep-debug c386.elf c_clang_i386_dwarf3.debug` |
| `cpp_gcc_dwarf5_O0.debug` | `g++ "$map" -gdwarf-5 -O0 -o p5.elf p.cpp && objcopy --only-keep-debug p5.elf cpp_gcc_dwarf5_O0.debug` |
| `cpp_gcc_dwarf4_types.debug` | `g++ "$map" -gdwarf-4 -fdebug-types-section -O0 -o p4t.elf p.cpp && objcopy --only-keep-debug p4t.elf cpp_gcc_dwarf4_types.debug` |
| `cpp_clang_dwarf5_types.debug` | `clang++ "$map" -gdwarf-5 -fdebug-types-section -O0 -o pc5t.elf p.cpp && objcopy --only-keep-debug pc5t.elf cpp_clang_dwarf5_types.debug` |
| `ranges_gcc_dwarf4_O2.debug` | `gcc "$map" -gdwarf-4 -O2 -o r4.elf ranges.c && objcopy --only-keep-debug r4.elf ranges_gcc_dwarf4_O2.debug` |
| `ranges_gcc_dwarf5_O2.debug` | `gcc "$map" -gdwarf-5 -O2 -o r5.elf ranges.c && objcopy --only-keep-debug r5.elf ranges_gcc_dwarf5_O2.debug` |
| `long_gcc_O2.so` | `g++ "$map" -std=c++17 -gdwarf-5 -O2 -fPIC -shared -fvisibility=hidden -o long_gcc_O2.so long.cpp` |
| `scope_gcc_O2.so` | `g++ "$map" -std=c++17 -gdwarf-5 -O2 -fPIC -shared -fvisibility=hidden -o scope_gcc_O2.so scope.cpp` |
| `ret_gcc_O2.so` | `g++ "$map" -std=c++17 -gdwarf-5 -O2 -fPIC -shared -fvisibility=hidden -o ret_gcc_O2.so ret.cpp` (GCC 13.3.0 on Ubuntu 24.04 x86-64) |
| `globals_gcc_O2.so`, `globals_gcc_O2.debug` | `../globals.cpp` with `-g`, `../globals_bare.cpp` without: `g++ "$map" -fvisibility=hidden -fPIC -O2 -g -c globals.cpp`, the same without `-g` for `globals_bare.cpp`, `g++ -shared -nostdlib -Wl,-Bsymbolic` of both, `objcopy --only-keep-debug`, `strip` (GCC 13.3.0) |
| `globals_gcc_O0.so`, `globals_gcc_O0.debug` | the same with `-O0` |
| `places_gcc_O2.so`, `places_gcc_O2.debug` | `../globals_places.cpp` and `../globals_places_b.cpp`: `gcc "$map" -fvisibility=hidden -fPIC -O2 -g -c` of each, `gcc -shared -nostdlib -Wl,-Bsymbolic` of both, `objcopy --only-keep-debug`, `strip` (GCC 13.3.0) |
| `places_gcc_O0.so`, `places_gcc_O0.debug` | the same with `-O0` |
| `ends_gcc_O2.so`, `ends_gcc_O2.debug` | `../globals_ends.cpp`: `gcc "$map" -fvisibility=hidden -fPIC -O2 -g -c`, `gcc -shared -nostdlib -Wl,-Bsymbolic`, then `objcopy --only-keep-debug` and `strip` (GCC 13.3.0 on Ubuntu 24.04 x86-64) |
| `ends_gcc_syms.so` | the same linked file before `strip`, with its symbols and debug information |
| `trivial_gcc_O2.so` | `g++ "$map" -std=c++17 -gdwarf-5 -O2 -fPIC -shared -fvisibility=hidden -o trivial_gcc_O2.so trivial.cpp` (GCC 11.4.0 on Ubuntu 22.04 x86-64) |
| `trivial_clang_O2.so` | `clang++ "$map" -std=c++17 -gdwarf-5 -O2 -fPIC -shared -fvisibility=hidden -o trivial_clang_O2.so trivial.cpp` (clang 20.1.8 on Ubuntu 22.04 x86-64) |
| `vec_gcc_O2.so` | `g++ "$map" -std=c++17 -gdwarf-5 -O2 -mavx -fPIC -shared -fvisibility=hidden -o vec_gcc_O2.so vec.cpp` (GCC 11.4.0) |
| `vec_clang_O2.so` | `clang++ "$map" -std=c++17 -gdwarf-5 -O2 -mavx -fPIC -shared -fvisibility=hidden -o vec_clang_O2.so vec.cpp` (clang 20.1.8) |
| `dup_gcc_O2.so` | `g++ "$map" -std=c++17 -gdwarf-5 -O2 -fPIC -shared -fvisibility=hidden -o dup_gcc_O2.so dup_a.cpp dup_b.cpp` (GCC 11.4.0) |
| `calls_clang_O2.so` | `clang++ "$map" -std=c++17 -gdwarf-5 -O2 -fPIC -shared -fvisibility=hidden -o calls_clang_O2.so calls.cpp` (clang 20.1.8) |
| `calls_gcc_O2.so` | `g++ "$map" -std=c++17 -gdwarf-5 -O2 -fPIC -shared -fvisibility=hidden -o calls_gcc_O2.so calls.cpp` (GCC 11.4.0) |
| `anon_clang_O2.so` | `clang++ "$map" -std=c++17 -gdwarf-5 -O2 -fPIC -shared -fvisibility=hidden -o anon_clang_O2.so anon_a.cpp anon_b.cpp` (clang 20.1.8) |
| `fp16_gcc_O2.so` | `gcc "$map" -gdwarf-5 -O2 -fPIC -shared -o fp16_gcc_O2.so fp16.c` (GCC 13.3.0 on Ubuntu 24.04 x86-64) |
| `fp16_clang_O2.so` | `clang "$map" -gdwarf-5 -O2 -fPIC -shared -o fp16_clang_O2.so fp16.c` (clang 20.1.8 on Ubuntu 22.04 x86-64) |
| `tombs_gcc_O2_gc.so` | `gcc "$map" -gdwarf-5 -O2 -fPIC -ffunction-sections -fdata-sections -c -o tombs.o tombs.c`, then `ld.lld -shared --gc-sections -o tombs_gcc_O2_gc.so tombs.o` (GCC 11.4.0, ld.lld 20.1.8 on Ubuntu 22.04 x86-64) |
| `copies_gcc_O2.so` | `gcc "$map" -gdwarf-5 -O2 -fPIC -shared -o copies_gcc_O2.so copies.c` (GCC 11.4.0 on Ubuntu 22.04 x86-64) |
| `copies_gcc_O2_icf.so` | `gcc "$map" -gdwarf-5 -O2 -fPIC -ffunction-sections -c -o copies.o copies.c`, then `ld.lld -shared --icf=all -o copies_gcc_O2_icf.so copies.o` (GCC 11.4.0, ld.lld 20.1.8 on Ubuntu 22.04 x86-64) |
| `nocall_clang_O2.so` | `clang "$map" -gdwarf-5 -O2 -fPIC -shared -o nocall_clang_O2.so nocall.c` (clang 20.1.8 on Ubuntu 22.04 x86-64) |
| `zero_text` | `gcc "$map" -O2 -g -ffreestanding -nostdlib -static -fno-pie -no-pie -fno-reorder-functions -Wl,--section-start=.text=0 -o zero_text zero.c` (GCC 11.4.0, GNU ld 2.38 on Ubuntu 22.04 x86-64) |
| `zero_data` | `gcc "$map" -O2 -g -ffreestanding -nostdlib -static -fno-pie -no-pie -Wl,--section-start=.text=0x10000 -Wl,--section-start=.data=0 -o zero_data zero.c` (same tools) |
| `zero_gc_text` | `gcc "$map" $gc -Wl,--section-start=.text=0 -o zero_gc_text zero_gc.c`, where `gc="-O2 -g -ffreestanding -nostdlib -static -fno-pie -no-pie -ffunction-sections -fdata-sections -fno-reorder-functions -Wl,--gc-sections"` (GCC 11.4.0, GNU ld 2.38 on Ubuntu 22.04 x86-64) |
| `zero_gc_data` | `gcc "$map" $gc -Wl,--section-start=.text=0x10000 -Wl,--section-start=.data=0 -o zero_gc_data zero_gc.c` (same) |
| `zero_twin_text` | `gcc "$map" $gc -Wl,--section-start=.text=0 -o zero_twin_text zero_twin_a.c zero_twin_b.c` (same) |
| `zero_api.so` | `gcc "$map" -O2 -g -fPIC -shared -nostdlib -ffunction-sections -Wl,--gc-sections -Wl,--section-start=.text=0 -o zero_api.so zero_api.c` (same) |
| `zero_same_text` | `gcc "$map" $gc -Wl,--section-start=.text=0 -o zero_same_text one/zero_same.c two/zero_same.c` (same) |
| `zero_dir_text` | `gcc "$map" $ff -c one/zero_dir.c -o one.o`, `gcc "$map" $ff -g -c two/zero_dir.c -o two.o`, `gcc "$map" $ff -Wl,--gc-sections -Wl,--section-start=.text=0 -o zero_dir_text one.o two.o`, `ff` as below (same) |
| `zero_local_text` | `gcc "$map" $ff -c zero_local_live.c -o live.o`, `gcc "$map" $ff -g -c zero_local_dead.c -o dead.o`, `gcc "$map" $ff -Wl,--gc-sections -Wl,--section-start=.text=0 -o zero_local_text live.o dead.o`, where `ff="-O2 -ffreestanding -nostdlib -static -fno-pie -no-pie -ffunction-sections -fdata-sections -fno-reorder-functions"` (same) |
| `zero_local_data` | the same objects, `gcc "$map" $ff -Wl,--gc-sections -Wl,--section-start=.text=0x10000 -Wl,--section-start=.data=0 -o zero_local_data live.o dead.o` (same) |
| `zero_global_text` | `gcc "$map" $ff -c zero_global_live.c -o live.o`, `g++ "$map" $ff -fno-exceptions -fno-rtti -g -c zero_global_dead.cpp -o dead.o`, `gcc "$map" $ff -Wl,--gc-sections -Wl,--section-start=.text=0 -o zero_global_text live.o dead.o` (G++ 11.4.0, same) |
| `cut_gcc_O2.so` | `python3 cut.py`, then `gcc "$map" -gdwarf-5 -O2 -fPIC -shared -o cut_gcc_O2.so cut.c` (GCC 11.4.0 on Ubuntu 22.04 x86-64) |
| `cut_short_gcc_O2.so` | `gcc "$map" -gdwarf-5 -O2 -fPIC -shared -o cut_short_gcc_O2.so cut_short.c` (same) |
| `long_list.so` | `python3 long_list.py 6 20 100 l.s`, then `g++ -shared -nostdlib -Wl,--build-id=none -o long_list.so l.s` (G++ 13.3.0 on Ubuntu 24.04 x86-64) |

What each covers:

- `copies_gcc_O2.so`: GCC's IPA-SRA copy `split.isra.0` takes the two
  fields of `struct pair` in EDI and ESI. The copy's DWARF entry (an
  abstract origin's concrete instance) still lists the pointer `p`.
- `copies_gcc_O2_icf.so`: `tint(enum hue)` and `tone(enum tone)` have the
  same code. `--icf=all` leaves one copy, and both symbols give its address.
  `tint`'s DWARF entry gives the address too, but ld.lld 20 cuts `tone`'s
  entry to address 0. `use_both` calls `tone(1)` and `tint(2)` through the PLT.
- `nocall_clang_O2.so`: clang's dead-argument elimination drops the unread
  first parameter of the local `skip(int ignored, enum level l, enum pace p)`
  and keeps the name. The DWARF entry lists the three parameters with
  `DW_AT_calling_convention` `DW_CC_nocall`; `l` is in rdi and `p` in rsi.
  `use_skip` passes 1 and 2, then 2 and 1, in edi and esi.
- `fp16_{gcc,clang}_O2.so`: System V float parameters after a `_Float16`
  (in XMM0, so the floats after it start at XMM1), and an integer after a
  `float _Complex` (in XMM0; the `long` is in RDI).
- `ret_gcc_O2.so`: 8-byte class results under the Itanium C++ ABI. `Held`
  has a non-trivial destructor and is returned in memory, its address in RDI
  (`make_held`; `Keeper::held` takes it before `this`); `Plain` is trivial
  and returned in RAX (`make_plain`, `Keeper::plain`).

- `trivial_*_O2.so`: 8-byte classes that declare no member function but
  are not trivial for the purpose of calls: `ByMember` holds a member with a
  destructor, `ByBase` has such a base, `ByCopy` a member with a copy
  constructor. Both compilers return them in memory, the address in RDI.
  `Flat` is the trivial counter-case, returned in RAX.
- `vec_*_O2.so`: 32-byte results built with AVX. `Lane` holds one `__m256`
  and comes back in YMM0, `p` in EDI; `Triple` (three longs) comes back in
  memory, its address in RDI.
- `dup_gcc_O2.so`: two units define `Twin` differently. In `dup_a.cpp` it
  is trivial (RAX); in `dup_b.cpp` it has a destructor (memory, RDI).
- `calls_*_O2.so`: results whose special members are only declared (defined
  in no unit here), so none has an address and clang gives constructors and
  destructors no linkage name. A member, base, virtual base, empty base,
  array, nested array or anonymous member with a destructor or copy
  constructor puts the result in memory (RDI); a union holder, bitfields, a
  trivial empty base and a trivial class with a method come back in RAX.
  clang states `DW_AT_calling_convention` on each class; gcc does not.
- `anon_clang_O2.so`: two units each define `Pair` in an anonymous
  namespace, trivial in `anon_a.cpp` (RAX) and holding a member with a
  destructor in `anon_b.cpp` (memory, RDI).

- C fixtures: two compile units sharing `common.h` (structs, an anonymous union
  member, an anonymous struct type, bitfields, enums, typedefs, a 2-D array, a
  variadic function pointer, `const volatile`, globals through
  `DW_AT_specification`, a static local, a lexical block, a variadic function).
  GCC DWARF 2/4 and clang DWARF 3 describe bitfields with `DW_AT_bit_offset`,
  DWARF 5 with `DW_AT_data_bit_offset`. GCC uses `DW_OP_call_frame_cfa` frame
  bases (DWARF 2: location lists), clang `DW_OP_reg6`/`reg29`/`reg31`/`reg5`.
  DWARF 5 clang output uses `DW_FORM_strx*`, `DW_FORM_addrx` and
  `.debug_rnglists`; `-gdwarf64` gives 64-bit DWARF units.
- `-O2`: location lists, register locations and an inlined `helper` with no
  out-of-line copy.
- C++ fixtures: namespaces (`geo`, `geo::detail`, an anonymous namespace), a
  class with a vtable pointer and a static data member, inheritance, an enum
  class with an `unsigned char` base, bool and `long long` bitfields, template
  functions, a reference, `decltype(nullptr)` and a pointer to member.
  `-fdebug-types-section` puts the types in `.debug_types` (GCC, DWARF 4, with
  definitions outside their namespace linked by `DW_AT_specification`) or in
  DWARF 5 type units (clang), referenced with `DW_FORM_ref_sig8`.
- `ranges.c` at `-O2`: GCC splits `work` into hot and cold parts, so it has
  `DW_AT_ranges` (`.debug_ranges` for DWARF 4, `.debug_rnglists` for DWARF 5)
  whose first range, the entry, is above the cold part.
- `long.cpp`: four instances of one template whose names agree on their first
  256 bytes. Two names differ after 333 bytes and two after more than 2048
  bytes, past the 496 bytes the reader keeps whole.
- `scope.cpp`: two `Leaf` types (8 and 40 bytes) under a scope prefix of
  more than 2,048 bytes, and `R<b…, int>` and `R<b…, double>` over a
  131,072-byte identifier: names that agree on more than the reader reads
  or keeps. Built twice in different directories, the `.so` is the same
  (sha256 62ea1ff7…).
- `tombs.c`: `--gc-sections` removes the hidden, unreferenced `unused_scale`
  and `unused_level`. Their DWARF entries stay, with `DW_AT_low_pc` 0 and
  `DW_OP_addr 0x0`; `kept_sum` is at 0x1380 and `kept_level` at 0x3448.
- `zero.c`: a freestanding image linked with `.text` at 0 (`zero_text`:
  `first_mix` at 0, `second_mix` at 0x10) or `.data` at 0 (`zero_data`:
  `second_count` at 0, `first_count` at 4, `first_mix` at 0x10000). An
  entry at 0 there is real, not a tombstone: the image's symbol table has
  a function or object symbol of its name at 0.
- `zero_gc.c`: the same with `--gc-sections`, which removes `dropped_mix`,
  `dropped_step` and `dropped_total`; GNU ld writes 0 for their
  `DW_AT_low_pc` and `DW_OP_addr`, also where a section is at 0.
  `zero_gc_text`: `.text` at 0, `kept_mix` at 0, `kept_total` at 0x3000.
  `zero_gc_data`: `.data` at 0, `kept_total` at 0, `kept_mix` at 0x10000.
- `zero_twin_a.c` and `zero_twin_b.c` (`zero_twin_text`): two static
  functions named `pick`; the kept one (`zero_twin_a.c`, listed after
  that file's `STT_FILE` symbol) is at 0, and the removed one (and the
  removed `twin_use`) has `DW_AT_low_pc` 0 too.
- `zero_api.c` (`zero_api.so`): a shared library with `.text` at 0; the
  exported `api_mix` is at 0, listed in both `.symtab` and `.dynsym`.
- `one/zero_same.c` and `two/zero_same.c` (`zero_same_text`): the same in
  two files of one basename; the kept `pick` is `one/zero_same.c`'s. Both
  files' `STT_FILE` symbols are `zero_same.c` (GCC writes basenames).
- `one/zero_dir.c` (no debug information) and `two/zero_dir.c`
  (`zero_dir_text`): the kept static `step` of the first is at 0, and the
  removed static `step` of the second, of another prototype, has an entry
  at 0. Both files' `STT_FILE` symbols are `zero_dir.c`.
- `zero_local_live.c` (no debug information) and `zero_local_dead.c`
  (`zero_local_text`, `zero_local_data`): the kept statics `scale` and
  `tally` are at 0, and the removed statics of those names in the other
  file have entries at 0.
- `zero_global_live.c` (no debug information) and `zero_global_dead.cpp`
  (`zero_global_text`): the kept global `fetch` is at 0, and the removed
  C++ static `fetch` (no `DW_AT_external`) has an entry at 0.
- `cut.py`: writes `cut.c`, whose `long_enum` has 4,100 constants
  (`long_enum_NNNN` = NNNN * 3), past the reader's 4,096-member cap, and
  `long_weigh`, which compares with `long_enum_4099` (0x3009), a constant
  the cut leaves out. `cut_short.c` has a `long_enum` of two constants.
- `long_list.py`: writes the assembly of G++ with every variable's location
  list replaced by one list of 100 frame offsets.

The facts the tests assert (sizes, offsets, bit positions, frame offsets,
registers, low/high pc) were read from `llvm-dwarfdump --debug-info` (and
`--debug-types`) output of these files.
