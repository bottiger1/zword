# Library function signatures

A stripped or statically linked binary keeps the code of the library functions it links, but not their names. zword names them from signatures built out of the libraries themselves: `zword libsig-build` reads static libraries and object files, `apply_signatures` (CLI `zword libsig-apply`) matches the binary's function starts against them, and later answers show the names found as `library_match`.

## Workflow

```
zword libsig-build --store .zword --system                 # libraries installed here
zword libsig-build --store .zword /path/libfoo.a --set-version 1.2.3
zword libsig-build --store .zword --list
zword libsig-apply  --store .zword ./stripped-binary        # match and save
zword libsig-matches --store .zword ./stripped-binary --min-confidence medium
zword decompile --store .zword ./stripped-binary 0x401230   # sub_ names now show library names
```

Over MCP: `apply_signatures` and `signature_matches`. When the store has no set for the binary's architecture, `apply_signatures` first builds sets from the libraries installed on the server's machine (`build_system_sets: false` to refuse). Nothing is downloaded.

## Shipped sets

zword ships sets for runtimes whose licences permit it, built reproducibly by `signatures/build.sh` with zig 0.17.1 for `x86_64-linux` (ELF) and `x86_64-windows-gnu` (COFF): musl (Linux only), LLVM libc++ and libc++abi 22.1.8, zig's compiler_rt and its C library functions (zigc), and zlib 1.3.1. They match code that zig (or the same clang version with the same flags) built; sources, versions and licences are in `licenses/signatures/README.md`. They are applied with the store's sets that fit the binary's architecture and format by `zword libsig-apply` and the MCP tool `apply_signatures` (`--no-builtin` leaves them out; `zword libsig-apply --clear` removes the names afterwards). Nothing applies them as a side effect: importing a binary, by `zword import`, a sweep command, a one-call command or an MCP tool, leaves it without names from signatures, so its text does not depend on the command that brought it into the store. Once applied, the names appear on every route alike. (`zword import --no-library-signatures` and `ZWORD_LIBRARY_SIGNATURES=0` are still accepted and change nothing.)

The shown names (exact matches, below) reach the decompiler: a call to a matched start prints the library name, the function's own text is labelled `// name: <name> (inferred)`, the assumption line lists `callees matched by library signatures: <name> = sub_<addr>`, and a name the prototype database declares gives the call its argument count and types (source `signature_match`). Stored results are keyed by the binary's applied matches, so applying or clearing recomputes them. A callee whose code matched without an exact match keeps its `sub_<addr>` name; the assumption line lists it as evidence, and the function's own answer has `library_signatures.resembles`. The evidence takes three forms:

- `sub_<addr> ~ <name> (set <set>, prototype: <N> parameters)`: the only name whose code matched, of high or medium confidence, every reference the matched code makes checked and at least one confirmed, and a name the prototype database declares, each of the row's aliases (other names for the same code) declaring the same count (`and more` follows a variadic prototype's fixed count). On reference binaries with known names no such match was wrong, while weaker ones often were (short or reference-free code shared with unrelated functions). The `--readable` view names this callee, `<name>/*~*/` (`library name` in its guesses count), and shows at most the prototype's `<N>` arguments at its calls: an argument past them moves into a comment, `memset/*~*/(p, 0, n /*~ r9 */)`. It never adds or moves an argument: a call that shows fewer keeps them as shown, a variadic prototype trims nothing, and nor does a call where an argument past the count is one an XMM register passes (System V lists those after the integer ones, so a spurious integer argument could push a real one past the count).
- `sub_<addr> ~ possibly <name> (set <set>)`: any other match under one name. A candidate only; no view names it.
- `sub_<addr> ~ one of <a>, <b> (set <set>)`: identical code under several names (identical-code folding merges such functions). A list of candidates only; no prototype applies.

Runtimes whose licences leave signature data to the user are never shipped: build them from the toolchain that built the binary, which is also what makes them match (the bytes depend on the compiler version and flags):

```
# GCC: libgcc, libgcc_eh, libstdc++ and libsupc++ of an installed GCC (also found by --system)
zword libsig-build --store .zword /usr/lib/gcc/x86_64-linux-gnu/14/libstdc++.a /usr/lib/gcc/x86_64-linux-gnu/14/libsupc++.a /usr/lib/gcc/x86_64-linux-gnu/14/libgcc.a
# MSVC: from a Visual Studio developer prompt, --system reads VCToolsInstallDir (lib/x64:
# libcmt, libvcruntime, libcpmt, libconcrt, vcruntime, msvcrt_static) and the Universal CRT of
# UniversalCRTSdkDir and UCRTVersion (libucrt.lib); the variables may point at a copy of those directories
zword libsig-build --store .zword --system
```

Sets are generated on the user's machine rather than shipped because the libraries installed there are the ones its binaries link, and because tables derived from some sources (glibc is LGPL; libstdc++ is GPL with the runtime exception) are not cleared for redistribution here.

## What a signature is

For each function symbol defined in an executable section of an object file (ELF `STT_FUNC` or `STT_GNU_IFUNC`, local and global; COFF function symbols):

- the code bytes, `len` long (ELF `st_size`; COFF: up to the next function of the section, or its end);
- a mask over every byte a relocation can change. On x86-64 the relocated field is masked whole; relocations that the linker may relax mask more: `GOTPCRELX` (2 bytes before the field), `REX_GOTPCRELX`, `GOTTPOFF` and `GOTPC32_TLSDESC` (3 bytes before), `TLSGD` and `TLSLD` (the whole call sequence), `TLSDESC_CALL` (the call). On AArch64 only the immediate bits are masked (`CALL26`/`JUMP26` the 26-bit displacement, `ADRP` immlo/immhi, `ADD`/`LDST` lo12 the imm12, branches and literal loads their imm19 or imm14, `MOVW` the imm16); GOT and TLS forms mask the whole instruction;
- the first 32 masked bytes (the prefix; its first 16 bytes are the lookup key, the rest is compared after a key hit) and the FNV-1a 64 hash of the whole masked body;
- up to 8 references (strings first, then calls, then data): a direct call or jump to a named symbol; on x86-64 also a named data symbol or a string (its first 64 bytes) the code addresses through a PC-relative operand;
- the other symbols naming the same code (aliases), and the archive member.

## Matching and confidence

Every function start of the function index is a candidate. A signature hits when the masked bytes at the start equal its prefix and the masked body hashes to its hash. Each reference of a hit is then checked against the binary: the string at the referenced address, and the names at a call or data target. Names come from the image's tables and from the starts other matches name (both can contradict), and from the references of shown matches (learned names, which only confirm: when two shown functions call or address one place, the second one's expectation is checked against what the first one's library code says lives there). Matching runs three passes so learned names reach other candidates. A contradicted reference drops the hit (`rejected`). A function whose first import agrees and a later one does not may be listed as `matched` with `refuted: true` instead; it names nothing.

- `solid_bytes`: bits not masked, in bytes. A signature with fewer than 6 is never matched.
- `score` = solid bytes + 8 per confirmed reference. `high` from 32, `medium` from 16, otherwise `low`; a match with fewer than 12 solid bytes is `low` whatever its references (a stub that only calls `abort` is no evidence of one library function). On x86-64 a match is also `low` (`continues: true`) when the bytes after the signature's end are neither padding (`int3`, nop forms, zero fill), `endbr64`, nor another function start: the function is longer than the library function, whose code is only its prefix. A match whose bytes three or more library names share (an idiom such as a frame around one call) is `low` unless it has at least 32 solid bytes, even when references chose one name. A compiler-split cold path (a name containing `.cold`) is always `low`.
- `matched`: the hits name one function (names from several sets or versions, and aliases, count as one). `ambiguous`: identical code under several names; all are listed in `candidates` and none is chosen, unless exactly one has the most confirmed references.
- `rejected`: code matched, but every matching signature has a reference the binary contradicts; no name.
- `exact`: matched, medium or high, and every relocated field of the code was confirmed (`fields` below), recursively: a call target is a start the image's own tables or an import slot name as the expected function, or whose code is the expected function's with its own fields confirmed the same way (identical code other library functions share counts), or a function too short to index (below 6 solid bytes) whose whole masked body is there, ends at padding or another function, has its own fields confirmed the same way, and shares that body with no function of another name that addresses other places (such a function only confirms its callers and is never named); a data target holds the expected bytes (read-only or initialised data, or zero fill), and data a relocation sets part of (a vtable, a typeinfo, a table of functions or of `{id, function}` rows, or the first bytes of an unnamed function, whose calls a relocation sets) holds only when its other bytes match and every pointer addresses what the set recorded, the pointers covering every relocated byte: a function confirmed as above (a local symbol, such as a static function, only as the one of the data's own object file: data whose object the set does not say, as a `d` record, confirms no local symbol), or data whose own content holds, at most 8 levels deep (data that points back to data being checked, as an MSVC complete object locator addresses itself, holds as far as the rest of it does). An MSVC vtable also needs the slot before its symbol, the address of its complete object locator, to address the locator the set recorded: its type descriptor names the class, so a copy of the class under another name (identical virtual functions, folded by the linker) is not the library's. Its type descriptor's own first slot is the address of `type_info`'s vtable, which the runtime's sets name only as data of the same check: in a stripped image built with RTTI a library's vtables are therefore rarely confirmed, and functions that store them stay tentative. Data larger than the 64 bytes the set records of it does not hold (zero fill is read whole, up to 1 MiB). A thread-local field (ELF local exec `TPOFF32`, COFF `SECREL`) is checked in the image's thread-local block: its initialisation image, then zeros, every byte known and the whole place recorded; a place past the block contradicts. A field naming `__ImageBase` holds when it addresses the image's base; an image-relative (`ADDR32NB`) field is read from that base. A GOT slot also holds when the image's dynamic relocations bind it to the expected symbol (data imports such as a stream variable too). Equal initial bytes of writable data or zero fill do not say which object a place is, so one library object is one place: every exact match that confirms the same library object (an external symbol, a symbol of the signature's object file, or an unnamed field of one signature) by its bytes alone (thread-local data, and data reached through pointers, included) must find it at the same address, and where two disagree every match involved is inexact, as are the callers confirmed through them. A user function that is a library function's code on its own copy of the state, next to the library function, is thus inexact; in an image that holds only the copy it is exact under the library name, since its code and behaviour are the library function's. A byte copy of a pure library function is exact under the library name too. The code must also end where the function does (not `continues`), and every other signature hitting the start must be contradicted. A direct call or jump out of the code that the assembler resolved, with no relocation (to a static function of the same section), is a field too, naming the function it reaches; code holding one that no field describes (a set written before such calls were recorded, or a short jump out of the function) is never exact. A call to a function the signature's own object file defines must reach that object's function, whose own fields hold: another object's function of the same name (a static one) does not confirm it. A set without `fields`, a field that cannot be checked (a callee nothing names, a GOT slot the file leaves to the loader), or a masked byte no field covers leaves a match inexact. Exactness is the greatest consistent assignment: code that only confirms itself through a cycle of calls stays exact; any unconfirmed field in a chain makes every caller inexact. Only names from the image's tables, import slots and bytes contradict; a match never does. Only x86-64 is checked.
- `refuted`: every hit of the matched name has a field that addresses another place (a call target with another name, data with other bytes): the same code built around other data. Named nowhere.
- `tentative`: matched, medium or high, neither exact nor refuted. Evidence only (see above).
- `shown`: exact, and the image's tables do not name the start. Only shown names appear in other answers, and only their prototypes reach analysis. Functions below 12 solid bytes are never shown or tentative.

Precedence in answers: an annotation, then a name from the image's tables, then a library name. Pseudocode replaces only the `sub_<hex>` placeholder of a shown start; lines are never added or removed.

## Set file format `zword-libsig` version 1

UTF-8 text, one record per line, fields separated by tabs. Free text is escaped: bytes outside `!`..`~` and the characters `% , ; : = TAB` become `%XX`.

```
zword-libsig	1
set	name=<n>	version=<v>	arch=x86_64|aarch64	object_format=elf|coff	source=<path>	source_sha256=<hex>	generator=<text>	functions=<count>
compiler	<text>                (0 or more: the objects' .comment strings)
skipped	<reason>	<count>        (0 or more: functions or members not described)
d	<name>	<content>      (0 or more: data the library defines)
f	<name>	<len>	<hash>	<prefix>	<masks>	<aliases>	<refs>	<member>	[<fields>]
```

- `len`: decimal, 1 to 1,048,576. `hash`: 16 hex digits. `prefix`: hex of the first min(len, 32) bytes, masked.
- `masks`: `-` or `offset:maskhex,...`, sorted, not overlapping, inside the function. A mask bit 1 keeps the bit.
- `aliases`: `-` or comma-separated names (at most 16).
- `refs`: `-` or `offset:kind:adjust:target;...` (at most 8), kind `call`, `data` (the address of a named symbol: a type_info, vtable, global, or a function whose address is taken) or `str`. The referenced address is the field's address plus the field's value plus `adjust`; on AArch64 the field is the instruction and its value the branch displacement in bytes.

- `fields` (optional; sets written before it lack it and never match exactly): every relocated field of the code (at most 4096). `!` when some field could not be described, `-` when there is none, otherwise `;`-separated `[form]offset:adjust:content:target`. The form prefix: none for a 32-bit PC-relative displacement, `s` a sign-extended 32-bit address, `u` a 32-bit address, `q` a 64-bit address, `g` a PC-relative GOT displacement the linker may have relaxed (`mov` to `lea`, `call *` to `addr32 call`; the opcode before the field says which), `n` a 32-bit address relative to the image base, `t` a 32-bit offset from the thread pointer (ELF `TPOFF32`), `e` a 32-bit offset into the thread-local block (COFF `SECREL`). The place is the field's address (not for an absolute form), the image base (`n`) or the thread-local block (`t`, `e`) plus its value plus `adjust`. `target` names the symbol at the place (`-` for an unnamed place). `content` is the place's first bytes: `-` (not recorded, as for a call), `r<hex>` read-only, `w<hex>` initialised writable data (`..` for a byte a relocation of the data sets), or `z<count>` zero fill; at most 64 bytes. Content that reaches 64 bytes has `+<size>`, the place's whole size, after its bytes (`z64+<size>` for zero fill); content shorter than 64 bytes is the whole place. A set written before sizes were recorded has no `+<size>`: the size of 64-byte content of it is not known. `r` and `w` content may end with up to 8 pointers, `,<form><offset>=<adjust>=<target>`: at `offset` of the content, the relocated bytes hold the address of the symbol `target` (escaped as names are) less `adjust`, in form `q`, `u`, `n` or none (PC-relative, as a call in recorded code is); `l` before the form marks a local symbol of the data's object file. Offset `-8` (form `q` only) is the slot just before the place: COFF data 8 bytes into its section that no symbol precedes (an MSVC vtable after its complete object locator's address).

- `d` records give the first bytes of the data the library defines under an external name (`content` as in `fields`). A field that names a place without content, because its object only references the symbol, is checked by the data record of that name in any applied set (two sets that disagree give none).

A reader rejects the whole file on any malformed record, an unknown version, a count that differs from `functions`, or a prefix with bits its mask clears. A set's id is the SHA-256 of its file. Limits: 256 MiB per file, 1,000,000 functions.

## Stored data

- Sets: `<store>/libsig-sets/v1/<sha256>.zls`.
- Applied matches: `<store>/objects/<xx>/<binary id>/libsig/v1/rev-<n>.json`: a JSON document (`format: zword-libsig-applied`, `version: 2`; rows carry `exact`, `tentative` and `refuted`), a newline, and its SHA-256. A revision is staged and published by hard link; the 8 previous revisions are kept. Stored graphs, pseudocode and indexes are never changed, and no sweep profile is involved.
