# zword command and feature reference

This is the detailed command reference and per-format behaviour that used to be in the README. For a first introduction, read the [README](../README.md) and the [agent quickstart](quickstart-agents.md).

## Current commands

```text
zword inspect <path> [--offset N] [--limit N]
zword dyld-image <binary-id> <image-index> [--subcache BINARY_ID]... [--store DIR]
zword dyld-select <binary-id> <image-index> [--subcache BINARY_ID]... [--store DIR]
zword fileset-image <binary-id> <ordinal> [--store DIR]
zword fileset-select <binary-id> <ordinal> [--store DIR]
zword fileset-bytes <binary-id> <ordinal> <segment-index> [--store DIR] [--offset N] [--limit N]
zword macho-slice-select <universal-binary-id> <slice-index> [--store DIR]
zword macho-slice-bytes <slice-view-id> [--store DIR] [--offset N] [--limit N]
zword pe-imports <binary-id> [--store DIR] [--offset N] [--limit N]
zword pe-delay-imports <binary-id> [--store DIR] [--offset N] [--limit N]
zword pe-exports <binary-id> [--store DIR] [--offset N] [--limit N]
zword resources <file> [--type T] [--id ID] [--lang LANG] [--decode] [--items N] [--hex OFFSET:LENGTH] [--string ID | --message ID] [--mui FILE]... [--no-auto-mui] [--offset N] [--limit N]
zword cil-instructions <binary-id> <method-token-hex> [--store DIR] [--offset N] [--limit N]
zword cil-control-flow <binary-id> <method-token-hex> [--store DIR] [--offset N] [--limit N]
zword cil-persist <binary-id> <method-token-hex> [--store DIR]
zword cil-read <binary-id> <method-token-hex> <artifact-id> [--store DIR] [--offset N] [--limit N]
zword cil-decompile <binary-id> <method-token-hex> [--store DIR]
zword cil-read-decompilation <binary-id> <method-token-hex> <artifact-id> [--store DIR] [--offset N] [--limit N]
zword cil-sweep-prepare <binary-id> [--store DIR]
zword cil-sweep-run <binary-id> <sweep-id> [--store DIR] [--max-methods N]
zword cil-sweep-progress <binary-id> <sweep-id> [--store DIR]
zword cil-sweep-page <binary-id> <sweep-id> [--store DIR] [--offset N] [--limit N]
zword dex-class-methods <binary-id> <class-index> [--store DIR] [--offset N] [--limit N]
zword dex-method-code <binary-id> <class-index> <method-index> [--store DIR] [--offset N] [--limit N]
zword dex-method-instructions <binary-id> <class-index> <method-index> [--store DIR] [--offset N] [--limit N]
zword dex-persist <binary-id> <class-index> <method-index> [--store DIR]
zword dex-read <binary-id> <class-index> <method-index> <artifact-id> [--store DIR] [--offset N] [--limit N]
zword dex-decompile <binary-id> <class-index> <method-index> [--store DIR]
zword dex-read-decompilation <binary-id> <class-index> <method-index> <artifact-id> [--store DIR] [--offset N] [--limit N]
zword dex-sweep-prepare <binary-id> [--store DIR]
zword dex-sweep-run <binary-id> <sweep-id> [--store DIR] [--max-methods N | --all [--workers N] [--result-pages]]
zword dex-sweep-progress <binary-id> <sweep-id> [--store DIR]
zword dex-sweep-page <binary-id> <sweep-id> [--store DIR] [--offset N] [--limit N]
zword jvm-method <binary-id> <method-index> [--store DIR] [--offset N] [--limit N]
zword jvm-decompile <binary-id> <method-index> [--store DIR]
zword jvm-read-decompilation <binary-id> <method-index> <artifact-id> [--store DIR] [--offset N] [--limit N]
zword jvm-sweep-prepare <binary-id> [--store DIR]
zword jvm-sweep-run <binary-id> <sweep-id> [--store DIR] [--max-methods N]
zword jvm-sweep-progress <binary-id> <sweep-id> [--store DIR]
zword jvm-sweep-classes <binary-id> <sweep-id> [--store DIR] [--offset N] [--limit N]
zword jvm-sweep-page <binary-id> <sweep-id> [--store DIR] [--offset N] [--limit N]
zword wasm-function <binary-id> <index> [--store DIR] [--offset N] [--limit N]
zword wasm-persist <binary-id> <index> [--store DIR]
zword wasm-read <binary-id> <index> <artifact-id> [--store DIR] [--offset N] [--limit N]
zword wasm-decompile <binary-id> <index> [--store DIR]
zword wasm-read-decompilation <binary-id> <index> <artifact-id> [--store DIR] [--offset N] [--limit N]
zword wasm-sweep-prepare <binary-id> [--store DIR]
zword wasm-sweep-run <binary-id> <sweep-id> [--store DIR] [--max-functions N]
zword wasm-sweep-progress <binary-id> <sweep-id> [--store DIR]
zword wasm-sweep-page <binary-id> <sweep-id> [--store DIR] [--offset N] [--limit N]
zword source-import <directory> [--store DIR]
zword source-inventory <snapshot-id> [--store DIR] [--offset N] [--limit N]
zword source-search <snapshot-id> <query> [--store DIR] [--offset N] [--limit N]
zword source-read <snapshot-id> <path> [--store DIR] [--offset N] [--limit N]
zword source-build-symbols <snapshot-id> [--edition 2024] [--store DIR]
zword source-symbols <snapshot-id> <index-id> <name> [--role definition|reference] [--store DIR] [--offset N] [--limit N]
zword ipsw-inventory <path> [--offset N] [--limit N]
zword img4-inspect <path> [--byte-offset N] [--limit N]
zword materialize <archive> <entry-index> [--output-dir DIR] [--max-bytes N]
zword materialize-slice <fat-mach-o> <slice-index> [--output-dir DIR] [--max-bytes N]
zword materialize-img4-payload <path> [--output-dir DIR] [--max-bytes N]
zword decode-img4-payload <path> [--output-dir DIR] [--max-bytes N]
zword materialize-dmg-volume <path> <index> [--output-dir DIR] [--max-bytes N]
zword hfs-catalog <path> [--cursor JSON] [--limit N]
zword apfs-directory <path> <volume-oid> [--inode N] [--offset N] [--limit N]
zword apfs-file-extents <path> <volume-oid> <inode> [--offset N] [--limit N]
zword materialize-apfs-file <path> <volume-oid> <inode> [--output-dir DIR] [--max-bytes N]
zword materialize-hfs-file <path> <locator-json> [--output-dir DIR] [--max-bytes N]
zword import <path> [--store DIR] [--max-input-bytes N]
zword analyze <path> --address 0xADDRESS [--store DIR] [--max-input-bytes N]
zword analyze-id <binary-id> --address 0xADDRESS [--store DIR]
zword decompile-id <binary-id> --address 0xADDRESS [--graph-artifact-id ID] [--store DIR]
zword read-decompilation <binary-id> 0xADDRESS <artifact-id> [--offset N] [--limit N]
zword read-decompilation-diagnostics <binary-id> 0xADDRESS <artifact-id> [--offset N] [--limit N]
zword read-semantic-document <binary-id> 0xADDRESS <artifact-id> <ir|ssa|hir|go_recovery|macho_cleanup> [--offset N] [--limit N]
zword read <binary-id> 0xADDRESS [--store DIR] [--offset N] [--limit N] [--artifact-id ID]
zword sweep-prepare <binary-id> [--store DIR] [--max-candidates N]
zword sweep-run <binary-id> <sweep-id> [--store DIR] [--max-candidates N]
zword sweep-export <file-or-binary-id> --output FILE [--store DIR] [--workers N] [--readable]
    [--no-classes] [--no-annotations] [--no-types] [--no-names] [--readable]
zword sweep-progress <binary-id> <sweep-id> [--store DIR]
zword sweep-page <binary-id> <sweep-id> [--store DIR] [--offset N] [--limit N]
zword sweep-integrity <binary-id> <sweep-id> [--kind native|cil|dex|jvm|wasm] [--store DIR] [--offset N] [--limit N]
zword sweep-ranges <binary-id> <sweep-id> [--store DIR] [--offset N] [--limit N]
zword sweep-inline-data <binary-id> <sweep-id> [--store DIR] [--offset N] [--limit N]
zword xref-build <binary-id> <sweep-id> [--include-data] [--store DIR]
zword xref-to <binary-id> <index-id> 0xTARGET [--store DIR] [--offset N] [--limit N]
zword xref-from <binary-id> 0xADDRESS <graph-artifact-id> [--store DIR] [--offset N] [--limit N]
zword read-native-bytes <binary-id> 0xADDRESS [--store DIR] [--length N] [--allow-short]
zword read-native-bytes <binary-id> 0xADDRESS --rows [--record SIZE|TYPE] [--count N] [--raw] [--store DIR]
zword instructions-at <binary-id> 0xADDRESS [--store DIR] [--count N]
zword catalog [--binary-id ID] [--store DIR] [--offset N] [--limit N]
zword strings-build <binary-id> [--store DIR]
zword strings <binary-id> [--index-id ID] [--query TEXT] [--ignore-case] [--min-length N] [--encoding ascii|utf8|utf16le] [--section NAME] [--address 0xADDRESS] [--store DIR] [--offset N] [--limit N]
zword strings-xrefs <binary-id> [string filters] [--reference-index-id ID] [--max-references N] [--store DIR] [--offset N] [--limit N]
zword functions <binary-id> [--sweep-id ID] [--name NAME] [--name-contains TEXT] [--ignore-case] [--address 0xADDRESS] [--containing 0xADDRESS] [--status complete|partial|unsupported|failed|pending] [--probe-limit N] [--store DIR] [--offset N] [--limit N]
zword symbols <binary-id> [--view all|static|dynamic|imports|exports] [--query TEXT] [--ignore-case] [--store DIR] [--offset N] [--limit N]
zword decompile-at <binary-id> 0xADDRESS [--limit N] [--store DIR]
```

Commands write JSON to stdout. `analyze` captures an immutable input and records a reachable disassembly graph for x86-64, AArch64, linked i386 ELF or PE, and linked little-endian ARM32 ELF in ARM or Thumb mode. `decompile-id` lifts a stored graph into IR and SSA and persists C-like pseudocode with byte and address provenance. Unsupported effects and uncertain function boundaries remain explicit. `sweep-prepare` discovers candidates and records unexplored executable ranges. Repeated `sweep-run` calls decompile bounded slices. Separate processes can claim different candidates concurrently and resume after restart. Stored graphs, pseudocode, and diagnostic pages use immutable artifact IDs.

`inspect` recognizes IMG4/IM4P wrappers, PS5 SLB2 v3 outer tables, UDIF disk images, encrypted DMG signatures, HFS volumes, APFS containers, dyld shared caches, and Java class headers by content. `img4-inspect` reports wrapper metadata and the payload offset. `materialize-img4-payload` copies the original payload bytes with their encoding intact. `decode-img4-payload` expands supported plaintext `complzss` and LZFSE into a separate child, capped at 1 GiB by default. `materialize-dmg-volume` decodes one supported UDIF block map into a raw volume. APFS inspection verifies supported checkpoints and reports volume metadata. Use `hfs-catalog` and `materialize-hfs-file` to select an ordinary data fork without mounting the volume. Dyld inspection reports mappings, image paths, and subcache references for the supplied file.

Successful MCP ZIP, Mach-O slice, Image4, and UDIF materializations return an `origin_id`. Save this alongside the child binary ID. `read_child_origin` and `zword child-origin` reopen its digest-verified source record after restart, including when the parent and child snapshots are offline. [Agent workflow](agent-workflow.md)

For core WebAssembly modules, `inspect` inventories functions, imports, and exports. `wasm-function` shows validated operators, exact byte spans, and bounded operand and control stack previews. Use `wasm-persist` once, then `wasm-read` with the returned ID for verified operator pages after restart. `wasm-decompile` saves structured stack pseudocode with per-operator byte provenance, and `wasm-read-decompilation` pages it with its own artifact ID.

For Android DEX, `dex-decompile` saves register-slot pseudocode for integer and floating-point operations, checked branches and switches, and supported calls, fields, arrays, and references. Calls retain their encoded method IDs, dispatch kinds, register arguments, and any linked `move-result`. Paged exception regions retain protected ranges and ordered catch targets. Dynamic invocation, array-data fills, and analysis budgets can still produce partial results. `dex-read-decompilation` reopens saved profiles by artifact ID after restart. Use `dex-persist` and `dex-read` for an immutable decoded instruction artifact.

Use `android-jni-binding <apk-id> <dex-member-index> <elf-member-index> <class-index> <method-index>` on an imported APK. Use the original archive indexes and the DEX global method ID. The result records the declared signature, the library initializer, and a static ELF export candidate for a supported ARM64 or x86-64 library. Runtime resolution remains unknown. Use `read-android-jni-binding <binding-id>` to retrieve the saved evidence after detaching the original APK.

Materialize the selected ELF member, import it, and save the native decompilation with `decompile --detail full` at the binding's candidate address. Use `android-jni-render <binding-id> <native-artifact-id>` to apply the verified declaration to supported void bodies. The result identifies the original native pins and any remaining assumptions. The two saved artifacts can be used after restart with the APK and ELF snapshots detached.

A binding can also record original call-site evidence for a supported Android Bionic `TIOCSWINSZ` operation. The typed view applies its three-argument contract to that exact site when the proof matches the saved graph. See the [Android request definition](https://android.googlesource.com/platform/bionic/+/android-15.0.0_r1/libc/kernel/uapi/asm-generic/ioctls.h) and [Bionic call implementation](https://android.googlesource.com/platform/bionic/+/android-15.0.0_r1/libc/bionic/ioctl.cpp).

For Java class files, use `inspect` to find method indexes and `jvm-decompile` to save stack-slot pseudocode, source byte spans, and ordered exception table entries. The current profile also renders standard lambda, string concatenation, and null constant bootstraps. Other bootstrap calls retain their metadata and report partial coverage when their stack effects can be determined. `jvm-read-decompilation` pages saved artifacts from both profile versions after restart. `jvm-method` pages structural instruction boundaries and encoded operands by byte offset.

For a whole Java class, JAR, JMOD 1.0, or ZIP containing class files, prepare a sweep and run bounded slices using its `sweep_id`. Multiple processes can share the store and claim different methods. `jvm-sweep-classes` lists the original class members and class inventory diagnostics. `jvm-sweep-page` gives the class binary ID, method index, status, and saved pseudocode pin. Materialize a nested JAR before preparing its sweep.

Use `dex-sweep-prepare` to get a sweep ID for one standard DEX. Run `dex-sweep-run --all` to process the sweep in one command, or use `--max-methods` for bounded slices. The full run accepts `--workers` from 1 to 16 and defaults to 1. On Linux and macOS, the effective batch size and worker count also depend on the process's open-file limit. Multiple CLI or MCP processes can share a sweep ID and claim different methods. If all remaining methods are claimed by other workers, the full run returns the current progress. Rerun it with the same sweep ID to resume unfinished work.

`dex-sweep-page` lists the class index, global method ID, status, and saved pseudocode pin for each result. Add `--result-pages` to a full run to stream a progress object followed by the same page objects as newline-delimited JSON. New sweeps use profile v3. Existing v1 and v2 plans resume with their original renderers and pins. For an APK with several DEX members, materialize and sweep each member separately.

Use `source-import` to capture an immutable directory snapshot with file digests, literal UTF-8 search, and byte paging. Build a Rust syntax index with `source-build-symbols`, then use its `index_id` with `source-symbols` for exact-name lookup. Results give the declaration or reference kind, relative path, file digest, one-based line, and half-open byte range. Raw identifiers are searchable without `r#`. The index records Rust syntax, including macro invocation names. Name resolution, type inference, and macro expansions are outside its coverage.

Use `wasm-sweep-prepare` and `wasm-sweep-run` to process all local function bodies in a core module. Multiple CLI or MCP processes sharing the store can run slices against one sweep ID. `wasm-sweep-page` identifies every function index and pins each saved pseudocode result. The imported function prefix is counted separately because those functions have no local body.

For managed PE, `inspect` reports the CLI directory, MethodDef tokens, and available CIL body ranges. Use `cil-decompile` for stack-slot pseudocode and `cil-read-decompilation` to reopen the result by artifact ID. Saved rows include IL offsets, file offsets, and source bytes. The v2 profile follows the stack effects of supported calls, constructors, and field and string instructions. Generic method instantiations, indirect calls, and exception handling can produce partial coverage. Use `cil-instructions` for encoded instructions and `cil-persist` with `cil-read` for saved transfer and exception boundary records.

Use `cil-sweep-prepare` and repeated `cil-sweep-run` calls to process a whole managed assembly. Agents can share the sweep ID across CLI and MCP processes. `cil-sweep-page` gives each MethodDef token, its coverage status, and a saved pseudocode pin. Bodyless methods report `absent` and count as unsupported in sweep progress.

For dyld caches, `dyld-image` reports the selected embedded Mach-O header, command headers, and verified segment and section backing. Use `dyld-select` for a binary ID that analyzes a selected image at its original virtual addresses across verified cache files.

For universal Mach-O, `macho-slice-select` and the `select_macho_slice` MCP tool create an 80-byte view backed by the imported universal binary. Use the view ID for targeted analysis and sweeps at the original virtual addresses. `macho-slice-bytes` and `read_macho_slice_bytes` return bounded pages with offsets into both the slice and the parent. Use `materialize-slice` when you need a standalone thin file.

For a clear ARMv7 Mach-O, an `armv7_macho_entry` record identifies the observed tagged entry and a verified Thumb interval. Pass its canonical `start` to `decompile` or `decompile-at` on the thin image or retained view. This route analyzes the bounded entry and records direct calls without following their off-window destinations. The result remains partial where ARMv7 Darwin arguments or ABI effects are unresolved. Use the canonical address and returned pins to reopen the graph and pseudocode.

For PE32 and PE32+ images, `pe-imports`, `pe-delay-imports`, and `pe-exports` page their respective tables with original file offsets. For an ARM64X, ARM64EC or x86 CHPE hybrid image, `inspect` adds a `pe_hybrid` section: the code map with each range's architecture (ARM64, ARM64EC, x64, x86) and file offset, the entry-point ranges, redirections, auxiliary IATs, the extra x64 runtime functions and the x64 view that the ARM64X dynamic relocations describe, with `partial_reasons` for rows that do not check. Sweeps of ARM64X images from profile v121, `analyze`, `decompile` and `instructions-at` decode each range with its own instruction set and label candidates with `code_architecture`. Delay imports include both the encoded lookup and address table values. Exports include aliases and forwarder strings. The managed `cil-control-flow` command pages transfers and target validation for one method. For Mach-O filesets, `inspect` lists embedded images. Use `fileset-image` and `fileset-bytes` for original segment mappings and bytes. Use `fileset-select` to create a member-specific binary ID for the native analysis and sweep commands.

Use `apfs-directory` to page catalog entries from the selected live APFS checkpoint. Pass a regular file's inode to `apfs-file-extents` to page verified catalog mappings or to `materialize-apfs-file` to stream its data fork to a content-addressed child. Extraction supports empty files and ordinary fragmented files up to 64 MiB. Encrypted, compressed, sparse, and shared forks have explicit unsupported states.

## Apple platform commands

```text
zword kernel <path> [--view summary|kexts|syscalls|mach-traps|mig|classes|names|find|pointer|callers] [--kext BUNDLE_ID] [--query TEXT] [--address 0xADDRESS] [--store DIR] [--offset N] [--limit N]
zword kernel-sweep <path> [--kext BUNDLE_ID]... [--workers N] [--time-budget S] [--store DIR]
zword dyld-cache <cache> <action> ...
zword firmware <operation> <input> ...
zword apple <path> <operation> [--member NAME] [--aea-key KEY] [--aea-private-key PEM] ...
```

`kernel` reads an IM4P, raw or fileset kernelcache and answers about its kexts, system calls, Mach traps, MIG routines, IOKit classes and vtables, fixed-up pointers and callers across kexts; names derived from tables and vtables are labelled inferred with their source. `kernel-sweep` runs resumable per-kext sweeps. `dyld-cache` reads a split dyld shared cache (subcaches and `.symbols`, slide info v1-v5, cross-image stubs, ObjC tables) and `select` returns a cache-aware image view. `firmware` handles iBoot, SecureROM, SEP, DeviceTree, trust caches and IM4M, with an inferred load base and its evidence; `decrypt` needs a user-supplied IV and key. `apple` reads IPSW and OTA components, APFS OS volumes (sealed, snapshots, firmlinks, compressed, sparse and cloned files), pbzx, xz, Apple Archive and AEA containers and RTKit firmware; AEA profile 1 is decrypted only with `--aea-key` or `--aea-private-key`. Run `zword <command> --help` for each command's operations and options. The MCP tools are `kernelcache`, `kernelcache_select_kext`, `dyld_cache`, `apple_firmware` and `apple_platform`.

## One-call questions

These commands answer a question about a native binary from a file path or a binary ID alone. A path is imported on first use, and no sweep is needed:

```text
zword find-function <path-or-id> <name> [--contains] [--ignore-case] [--detail brief|full]
zword function-at <path-or-id> <address> [--detail brief|full]
zword function-coverage <path-or-id>
zword decompile <path-or-id> <name-or-0xaddress> [--text] [--no-names] [--readable] [--max-bytes N] [--offset N] [--detail brief|full]
zword xrefs <path-or-id> <name-or-0xaddress> [--detail brief|full]
zword callers <path-or-id> <name-or-0xaddress> [--detail brief|full]
zword callees <path-or-id> <name-or-0xaddress> [--detail brief|full]
zword find-string <path-or-id> <text> [--exact] [--ignore-case] [--detail brief|full]
zword prepare <path-or-id> [--wait] [--no-strings]
```

The seven question commands print a brief answer by default: the whole answer, its `status`, `partial` (the incomplete sources of a partial answer), `inferred` (the keys whose content is inferred), and `binary_id` when the target was a path. `--detail full` prints the same answer with its provenance: index summaries and IDs, artifact pins, coverage, function extents and evidence, every call or string site, the `input` record of a path, and the notes. Every key of a brief answer has the same value in the full answer. `decompile --text` prints the pseudocode alone either way; while the class layer is left out because its reference index was not built within the budget (`classes.status: "preparing"` in the JSON), the text starts, after a `// partial:` line, with `// classes: left out (...)`. See [brief and full answers](agent-workflow.md#brief-and-full-answers).

`decompile` prints the stored pseudocode with every comment by default, so the text says what was inferred (`/* arguments inferred */`) and what it assumes (`// assumes:`). `--readable` (MCP: `readable: true`) prints, besides its guesses (below), the quiet view: the stored text without the comments nearly every function repeats, which are `/* arguments inferred */` after a call, the address comment after a string literal, and the standard clauses of the `// assumes:` header (calls with inferred arguments, saves not shown, folded argument stores, stores overwritten before a read, an intact stack cookie or canary). The header keeps any other clause and is left out when none is left. The marker `/*?*/`, `/* tail call */` and other comments stay. In every view, the first page of a partial decompilation starts with `// partial: <reason>`, the first stored diagnostic, its address and the number of further diagnostics. `--verbose` (MCP: `verbose: true`) is accepted and changes nothing. The quiet view changes only what is printed: the stored text, its tokens, the artifact IDs and the JSON metadata (`decompilation.confidence` and the rest) are the same, `--offset` and `next_offset` count stored lines, and evidence line records (`--evidence`) are always the stored lines (a partial function's `// partial:` line is the answer's `partial_line`). See [what the quiet view leaves out](pseudocode-semantics.md#the-quiet-view).

`decompile` also shows variable names inferred from evidence, read-time only: a local or a register-named parameter passed whole as a named parameter of a library function whose prototype typed it takes that name (`fd`, `buf`, `lpFileName`; every such call must agree, and generic names such as `s`, `p` or `x` say nothing), the only assignment of a well-known call's result takes its usual name (`strlen` gives `len`, `fopen` `fp`, `CreateFileA` `hFile`), and the integer counter of a `for` loop that starts at a constant and is stepped by one, assigned only in its header, is `i`, `j` or `k` by nesting. Names are unique in the function (`_2` on a collision), never a keyword, type or register, and every page of a function shows the same ones. An annotated variable name wins, and a variable another layer rewrote keeps that text. The answer's `names` lists each name with the stored identifier (`was`) and its source; annotation keys stay on the stored identifiers. With `--readable`, a whole function and a PDB loaded (`types-load`; one loaded by an older zword has to be loaded again), a local the optimiser keeps in registers has the name the PDB gives its value, listed under `names.debug_info` (source `debug_info`). The variable keeps its number where the record is known to be unreliable: two values of the local are in use at once, a loop counts down what the source counts up, the local also lives in memory, the compiler shares or rearranges the code, what a value was computed from is still there beside it (`room = cap - used; if (room < 0) room = 0;` with `cap` read later), a conditional move, a minimum or a maximum takes or leaves a computed value, each reader of the value adds something to it (`at = 3 * n; at += p->n;` can be computed that way, with `at` recorded for `p->n`), or the record has the value only in registers for arguments, up to a call; also for an inlined function's local, the register of a parameter, and a name that is a macro, a type or stands in the text for something else. A name can still be that of another local: for two locals exchanged (`t = a; a = b; b = t;`), an old copy (`old = n; n = x;`), and two locals with one value (`k = n;`, or the constant two loops start from), the compiler writes nothing that tells them apart. In that view such a local also has its type from the PDB where that is a pointer to a structure the PDB defines and not to a `const` one, unless a user typed the variable; where the code uses it as something else, the use has a cast. A second variable of the same name has a number (`part_3`) that no local of the source has. `--no-names` (or `--no-annotations`) prints the stored identifiers.

`--readable` (MCP: `readable: true`) also prints the likelier rendering where the default text keeps the one that is exact whatever the source was: a function that returns no value on some path as `void`, and an equality compare without a NaN test as `a != b`, a loop that counts a variable nothing else uses up to a constant as a `for` loop, the frame of a function that lets a frame address go as one structure local whose members are the objects its accesses suggest (`struct frame_f frame`), stack slots nothing else reaches as locals and parameters (`local_18`, `home_10`, `stack_28`), and, with the class layer, `this` of a function one class's vtables hold without proof, a parameter every caller passes an object of one class in, `this` of a function that stores one class's vtable in it, and `this` of a function several classes' vtables hold, as `struct Class_X *` of the likeliest class. The view of a whole function also leaves out the saves of preserved registers the default text prints because an index may reach them, where the image's unwind data names the store as the save, and the exception state of `__CxxFrameHandler3`, and names both in the `// assumes:` line. Each guess is marked `/*~*/`, `// guesses: N marked /*~*/ (...)` before the declaration counts them, and the answer's `readable` object gives the counts by kind. Guesses are made on the whole function, and each page of a longer one has those of its lines. With the class layer it also names the tables of an ELF image that only have the form of a class's vtable, {offset, typeinfo of a class, code...}, as `&Dog::vftable` where the default text prints `&g_4038`. These names have no mark and are not counted: the `// assumes:` line says that such tables are the classes' vtables and lists each with its address. It is a view like the quiet view: nothing is stored and the text without it does not change. See [the readable view](pseudocode-semantics.md#the-readable-view---readable).

Each command prepares what it needs inside the call: a function index from discovery and the image's name tables, a quick reference index from one linear decode of the indexed functions, and a string index. Preparation is bounded by `--budget-ms` (default 2000). A result with `status: "preparing"` carries a progress fraction and is continued by running the same command again. `decompile` returns the whole function, and pages only when it exceeds `--max-bytes`. Function starts found by decoding, extents without a declared size, and reference rows are inferred, and results say which is which. The MCP tools `find_function`, `function_at`, `decompile`, `xrefs`, `callers`, `callees`, and `find_string` are the same operations. On a kernelcache, `--kext BUNDLE_ID` answers for one kext; on a dyld shared cache path, `--image` answers for one cached image by index, install name or basename (the two cannot be combined). See [the agent workflow](agent-workflow.md#one-call-tools).

`find-function` prints its rows in `matches`, which was called `functions` before. Each row has a `kind`, a `section` (or `null` when the header tables name none), and `decompilable`, plus `decompilable_reason` when that is false. `kind` is one of four values:

- `function`: a function start in the function index.
- `import_thunk`: a stub or PLT entry that jumps through an import slot.
- `import`: an import slot that the loader fills with the imported address. It is not code.
- `data`: a symbol-table name for an address that no table or discovery marks as a function start, such as a variable, a constant or a pointer. It is not code.

`diff OLD NEW --view added` and `--view removed` list the functions of one build with no counterpart in the other. Import thunks and functions only the C++ runtime or the standard library can define are only counted, in `runtime_and_thunks`; `--show-runtime` lists them. Those are members of the library's classes and class templates, functions with a name reserved to the library (`std::__x`, `_M_x`), and code that lies among the runtime's own. Other functions in namespace `std`, such as an `operator<<` or a `std::hash` for a container, may be the program's and are rows. A pair that code or structure alone made between functions of two different names is a row of these views too, with `weak_match` naming the other function: it may be a renamed function, or a new one that hides behind a function that is gone. The pair stays in `changed` or `identical`, where its row has `weak_match: true`, and the summary counts them in `weak_matches`. So is an exported function that is paired so with one that has no name, in a build that exports others and not this name. No other pair with a nameless function is marked: a new function that is not exported can hide behind one in a stripped build.

To compare a build of source you have (OURS) with a new release (NEW), diff OURS with the old release (OLD) first and pass its `diff_id`: `diff OURS NEW --view changed --except-changed-in ID --except-same-change`. Each row shown then says in `in_third_build` whether OLD has the change already. `status` is `already_there`, `new`, `partly` or `not_known`; the lists `already_there` and `new` name what the change adds (`+`), takes away (`-`) or fills with something else (`~`): a function called by name (`call`), the slot of a virtual call, a text, a name used, the contents of named data, a constant or a limit (`limit 0x3 | 0x4` divides between 3 and 4, whichever of `x <= 3` and `x < 4` the compiler wrote). The lists are a selection of what a function does and prove nothing. `already_there` is said only where the diff of OLD and NEW proves that the function has the same code in both, with its split-off parts and exception handlers, on no assumption; that diff must be in the store, so run `diff OLD NEW` first. Without this proof, a function of which all that is listed is in OLD is `partly` at most, and `unproven` says what is missing: a condition, an operand or a handler may still have changed. `still_differs` names other kinds of facts that differ between OLD and NEW (numbers, member offsets, arithmetic, tests for zero) and `not_read` what could not be compared; the answer is then `not_known`. `--except-already-there` leaves out the rows that are `already_there`, and no others.

A diff of two releases has many rows with one cause, and some rows and views name it. None of them takes a row off the list.

- `explained_by` in a row of `--view changed` (x86, ELF with symbols): the two functions have the same instructions, padding aside, and every operand that differs is the slot of a call through an object's table. `added` names the virtual functions that classes of the new build have more, which move exactly those slots, and `slots` has each old slot and the new one. `all_but` lists the kinds of change that this says nothing of: those of the row, and what the instructions refer to where it is not the same one by one (two arguments, or the arms of a condition, that changed places). `not_proven` names what could not be shown to be the same, for example `data` where an address lies inside an object and may be counted from another one that lies near (`names - 1`), or `texts` where two texts are equal up to their first zero byte and other bytes follow (a text of 16-bit letters, a list of texts). Read the rows that have either; only a row with neither has nothing else that differs. The explanation itself is `likely`, for the code does not say of which class the object is: a call that was changed to a function whose slot lies as far off reads the same. `--view shifts` names the added functions at a `call_slot` row in `added_virtual_functions`.
- `--view shifts` (x86): one row per operand that moved by the same amount in changed pairs with the same instructions (`kind`: `member_offset`, `call_slot`, `stack_offset`, `immediate`), most pairs first. For x86-64 ELF and PE it also compares, for every changed pair, which slots are called through a table and which member offsets are used, in the whole code of both functions with their parts. A pair where these sets differ is in a row of kind `one_sided`: `old_only` and `new_only` list the `call_slots`, `member_offsets` and `addresses` (offsets of members whose address is formed, as for a call of a method of a member) of one side that the other does not have. Registers, order, how often a number is used, accesses to the frame and, in a PE file, addresses counted from the base of the image do not count. Pairs with the same sets are one row, with up to three `examples`; `--name-contains` shows the row of one function.
  - Rows without `likely` come first in the list, those with a slot at their top. Nothing found explains them: read these. Besides changes of the source they are code of a function that was inlined in one build and is not called in the other, and arithmetic that the compiler folded into an offset.
  - Nothing explains rows with `as_far_as_moves_elsewhere` either; they come after the rows of operands that moved. Each number lies as far from one of the other build as other numbers moved, but fewer than three pairs with the same instructions make this very move. It may be the member that was added, in a function that alone uses what lies behind it, or a change from one member to another.
  - `likely: "moved"`: each number lies `delta` from one of the other build, and at least three changed pairs with the same instructions make the same move, or the tables of a class show it for a slot. A pair explained so has no row where a row of that kind and `delta` exists.
  - `likely: "inlined"`, at the end of the list: the functions in `callees` are called, or their address is taken, more often in one build, and they or what they call use the numbers that only the other build has. A changed check beside such a call is hidden there.
  - `addresses` has an offset only where the value it is added to is known to be a pointer: the function, or one it passes the value to, accesses memory through it. A getter that returns the address of a member, a pointer passed only to an import or through a table, and an index calculation (`&p->items[i]`, a loop over an array) are not listed. `pairs_with_unproven_addresses` counts the pairs in which one function alone adds some number to a value not known to be a pointer; most such sums are numbers. A negative offset in `addresses` is often the end of a loop or a step back from a pointer that was moved, not a member. An address in static data is never listed: one build may form it directly and the other from a register that holds another. So a static object's member exchanged for another one is not in this view.
  - Not listed either: a number that both functions use, in whatever object, so a call or access changed to a number the function has elsewhere; and a slot where the other function loads that entry through a pointer read at the start of an object, whether or not a call of it is found. In a PE file a slot called through the guard reads as a member offset. The unlikely part (`.cold`) of a function that was paired on its own and never jumps back shows places of the frame as negative offsets. Each block is read for one way into it. No row is no proof that nothing changed.
  - `one_sided` in the reply counts the pairs: `pairs_read`, `pairs_that_differ`, and of these `moved`, `inlined` and `unexplained`; `pairs_not_read` had code that could not be decoded.
- `--view edits` (x86-64): the changed pairs with the same calls, texts and uses of a name more (`+`) or less (`-`) often in the new build are one row, most pairs first. Often that is one change of a function which is compiled into all of them. What else differs in a pair is not said, so a row does not explain its pairs. `common_edits` counts single edits, whatever else a pair has; `pairs_alone_in_their_edit`, `pairs_without_edit` and `pairs_not_read` count the pairs that are in no row. One address can have two names: the linker folds equal functions into one, and an array ends where the next variable begins. A name that may stand for the same in both builds is no edit; `pairs_with_unsure_names` counts the pairs that have one, and `pairs_with_unsure_names_alone` those that have no other edit; with the pairs of the rows and the other three counts they are all of `changed_pairs`. Where it is not known which of two names an edit is about, the line says so. The filters of `changed` apply.
- `--view changed --changed-data` (x86-64): only the pairs whose functions both use data of one name (a table, a list of fields) that holds something else in the new build's file. The rows name it in `changed_data`: `changed` for data the program cannot write, else `changed_in_file`. Data that a constant table points to is compared too; `reached_from` names the table that the function uses. `pairs_with_data_not_compared` counts the pairs with data that was not compared, and `data_not_compared` lists why (`why`, `pairs`, up to three `examples`; a pair can have more than one reason). `pairs_without_changed_data` counts the rest: the data they use was compared and is the same (a number inside an instruction and an exception table are no data here). The rows and the two counts are all the changed pairs that the other filters leave. A text with a name (`const char msg[]`) is data like any other; a pair in which a text or a constant without a name (`x * 1.25f`) or the table of a switch is another is counted, not listed. In a file without symbols a text with zero bytes inside is known only up to the next place that the program refers to: where that is a later part of the same text, a change behind it is not seen, here and in `explained_by`. A row has its own `data_not_compared` where not all of its data was compared. Tables of virtual functions are not compared but counted, and a PE file gives no sizes of its data, so that all of it is counted. A table that changed while its functions stayed identical is in no row.
- `changed_parts` in a row with `cold_part` names the split-off parts (`f.part.0`, `f.cold`) that differ, with the kinds of change of each. `own_code: same_instructions` says that the instructions of the function without them are the same in both builds; what these refer to may still differ. A part that has no pair in the other build is not named.

`read-native-bytes --rows` prints the table at an address as records. Each row lists the fields that are not zero by offset: a pointer as its text, symbol or function, a number by its value; relocated pointers have the value the loader gives them. `layout` is `certain` (a function walks the rows with a count it is given, or `qsort` or `bsearch` is told their size, and the program cannot write the table), `likely` (the record size is read from the code or the data, and is the smallest one that fits, or it is that of the same static variable in at least three other instances of its function template, unless rows of that size have pointers only every other time), `as_asked` (you gave the size or the count) or `uncertain`, which prints no rows and says why in `reason`. A number that is only passed or stored with the address is not taken as a count. `values` says what the rows are: `constant` for data the program cannot write, else `values in the file; the program may change them`. The functions found to write such a table are in `written_by` (`at start-up` where start-up code reaches them) and `may_be_written_by`; the list is a help and never complete. A `?` behind a value says that start-up code stores over it. `--record` gives the record size, or the name of a type saved with `types-define`, whose field names are then used; `--count` gives the row count; `--raw` adds each row's bytes. `decompile` lists the tables a function names under `tables` (where the time of `--budget-ms` ends before the function and reference indexes are there, it says `tables_not_read`), and `diff --view pair` lists rows added, removed, changed and moved under `tables.compared`, matched by their text or symbol column. A row with another index is `moved`, also where only a row before it was added. A row that cannot be shown equal is `unproven`. `equal` and `changed` are said of data the program cannot write. For all other data the answer is `same_in_file` or `changed_in_file`: the two files are compared, which proves nothing of the running programs.

`function` and `import_thunk` rows are code (`decompilable: true`). `import` and `data` rows are not code. A `data` row adds `pointee`: what its stored bytes hold, read through Mach-O fixups (with the arm64e `pac` key and diversity), ELF relative relocations or import slots. `next` is written from the kinds on the page. `function-at` on an address in a gap that a data symbol holds adds `data_symbol`. The MCP tool `resolve_data` reads one data symbol in full. See [the agent quick start](quickstart-agents.md#3-one-question-one-call) for every `pointee` kind.

In a full answer to a call that named a path, `input.imported` is `true` when the call copied the file into the store. It is `false` when the store already held the same bytes, for example because an earlier call or another process imported them, a saved path record matched (`path_check: "sampled"`, not on Windows), or a concurrent call published the copy first. The `binary_id` is the SHA-256 of the file, so it is valid either way.

`zword sweep-run <binary-id> <sweep-id> --all [--workers N] [--time-budget S] [--candidate-deadline-ms N]` runs a prepared sweep to completion in one process and can be interrupted and resumed. A candidate whose analysis panics is recorded as a failed row (diagnostic `panic: ...`). One whose analysis ends the process (a stack overflow, an abort) cannot be caught in the process: each analysis marks its candidate in a journal file in the sweep's `claims` directory while it runs, and the next run of the sweep records a candidate that a dead process was analyzing alone as failed (diagnostic `aborted: ...`, failure kind `aborted`) without analyzing it again; candidates a dead process was analyzing together are each analyzed again, one at a time. `sweep-run --all` and `sweep-export` run the sweep in a child process and start it again after such a crash (a `sweep_restarted` event on stderr, at most 64 times, only while each crash leaves a new journal mark), so one function that crashes the analysis does not end the sweep; a child ended by an interrupt or a kill is not restarted, and on Linux the child ends with its parent. The MCP server runs the same sweep as a background job with `start_sweep`, `sweep_job_status`, and `cancel_sweep`.

`sweep-export` prepares or resumes the native sweep and exports its saved pseudocode through the same verified store readers used by MCP. The destination must be a new path in an existing directory on a filesystem with hard-link support. The TSV has no header. Each row contains the hexadecimal candidate address, sweep result status, standard base64 of the UTF-8 pseudocode, and a JSON object with artifact pins and any text metadata. A row with no pseudocode has an empty third field. The pseudocode is what `decompile` prints for the whole function in the same store: the read-time layers (saved annotations and library signature names, saved types, and the class layer's resolved virtual calls, `Class::slot_N` names, declarations typed from the function's own symbol, and the class of `this` and of parameters noted in the declaration, and with annotations the variable names inferred from evidence, see `decompile`), with every comment. `--no-classes`, `--no-annotations`, `--no-types` and `--no-names` leave a layer out as they do for `decompile`, and `--no-classes --no-annotations` exports the stored text byte for byte (no `// partial:` line either); `--verbose` is accepted and changes nothing. `--readable` exports the readable view of `decompile --readable`: the quiet view (see below), with the `// partial:` line first for a partial function, and the marked guesses (each row's JSON then counts its guesses under `readable`). Rows that show a layer are read back from the store after the sweep, on `--workers` threads; the class layer resolves the virtual calls of each function with indirect calls once and keeps the result in the store. The view changes only the text: the pins, `coverage` and `line_count` (stored lines) are the same, and the store keeps the stored text. The status of a row is the one `decompile` gives the function in the same view: where the stored text is complete but the types shown make a value another one than the code's, the row is `partial` in every status it has, its JSON says why in `partial_under_types`, and its text starts with the `// partial:` line. The other way round, where all the stored text is partial for is a stack argument that may be read wider than it was written, and the callee's prototype declares it no wider, the row is `complete`. Under `--readable`, a part of another function whose code that function's row prints is one line, `// part of f (0x...), printed there`, with the status `part`: it is no complete text. Its JSON gives the owner's `address` and the `status` of the owner's text under `part_of`, and in `status` that of the part's own text, which the store and an export without `--readable` have; the summary counts these rows in `parts`, and `complete_under_types` and `partial_under_types` go by their own texts. The command prints a JSON summary with the sweep ID, discovery and result counts, the number of rows exported, in `partial_under_types` how many of them are partial for the types alone, and in `complete_under_types` how many are complete by them. The counts of the sweep are of the stored texts, which hold no types, and so are the statuses of `lookup`, `search`, sweep progress, `catalog` and `diff`. Unsupported or failed discovery and interrupted runs that leave pending work have `exported: null`. Retry with the same store and discovery options to resume.

For AArch64 register-width evidence, read the pinned decompilation's `ir` document with `read-semantic-document` or the MCP tool `read_semantic_document`. Base64-decode each `data_base64` page, concatenate bytes in order using `next_offset`, then parse the JSON. For a simple local witness, look for an exact `write` to the register slice `{"root":"x0","low_bit":0,"bits":32}` with `zero_extend_upper:true` immediately before an exact `register_return` in the same block. The instruction records include the original addresses and bytes. That write clears X0 bits 63–32 at the observed return. A write to the 64-bit slice supplies no such witness by itself.

To describe every recorded exit, check the reachability and completeness of the IR and look for a witness at each reachable return. A return reached without a witness, an unresolved exit, or a tail call keeps the function-wide claim open. The pinned `ssa` document separately reports the calling convention and return and tail-call counts. These facts describe machine behavior. The original source declaration, typedef, and signedness can remain unknown.

If a decompilation reports `macho_cleanup_available`, pass its decompilation artifact ID to `read-semantic-document` with `macho_cleanup`. The document traces action-zero AArch64 Mach-O landing pads from unknown entry register and memory values. It carries original LSDA rows, instruction addresses and bytes, direct branch targets, and the X0–X7 values at modeled calls. Schema 2 also carries symbolic immediate-offset memory accesses and any base writeback. A `memory_read_result` refers to the value assigned by the named load in the current trace. A signed load to W extends to 32 bits and clears the upper half of X. Follow `next_offset` and assemble the verified JSON from its base64 pages. The status remains partial because landing-pad selection, memory contents, and callee effects remain unresolved.

Schema 3 can end a trace segment with `conditional_branch`. The stop records the original word, the value and test, and the `taken` and `fallthrough` segments. Those paths inherit the preceding steps and the corresponding branch condition. Each path has an explicit stop, including `infeasible_branch` when a constant rules it out and `branch_depth_limit` when nesting is capped.

## Export every vtable

```text
zword vtables <path-or-id> [--query TEXT] [--out FILE] [--inferred] [--store DIR] [--budget-ms N]
```

`vtables` writes one line per slot of every vtable: a header line, then tab separated columns, tables in address order, without paging. `--query` keeps the tables of classes whose name contains the text (case-insensitive). With `--out` the lines go to a new file (an existing one is refused) and the reply counts them; without it they are printed. An error is printed as JSON and the exit code is 1. The tables, slots and names are those of `zword class`, and in an ELF image also those that `class` does not show: the table a class has while a base of another library is built, and tables that only a `_ZTV` symbol names (`-fno-rtti`).

| Column | Content |
| --- | --- |
| `class` | The class, `vtable_<address>` for a table that no RTTI names, or `typeinfo_<address>` where the name in the typeinfo could not be read. |
| `table` | The address of slot 0. |
| `subobject_offset` | Where in the object the pointer to this table is (0: the first table). |
| `slot`, `slot_offset` | The slot's number, and its byte offset in the table. |
| `kind` | `code`; `pure` or `deleted` (the runtime's routine for such a function, where a name shows it); `import` (a function of another module); `null` (a zero word: g++ writes two for the destructors of an abstract class that nothing defines); `unread` (the loader binds the slot to a symbol that could not be read). |
| `function` | The function's address, or `-`. |
| `name`, `name_source` | `symbol`: the function's name. `import`: the imported name. `annotation`: the name annotated for the function. `inferred`: `Class::slot_N`, as nothing names it. |
| `defined_by` | The class whose member the function is by its symbol, where that is the table's class or a base of it: the class itself overrides or introduces the function, a base means that it is inherited. `-` when the symbols do not say (also for thunks). |
| `source` | `msvc_rtti` or `itanium_rtti`; `symbol` for a table without RTTI that a sized `_ZTV` symbol covers; `vtable_store` for one without either whose address x86-64 code stores at the start of an object, `this` or one just allocated (inferred); with `--inferred` also `pointer_store`. |
| `entry` | `observed` when the word is a slot for certain: the sized `_ZTV` symbol covers it, or it is the first slot of a table with MSVC RTTI. `inferred` otherwise: other data right after a table can look like more slots. `possible`, only with `--inferred`: a function address behind a table with the end `unsure`; it is not counted as a slot. |
| `table_end` | `observed` (the sized symbol states it), `inferred`, `unsure` (see below), or `cut` (the table has more than the 1024 slots read). |

In a name, `\\` stands for a backslash, and control characters are escaped (`\t`, `\n`). When something is left out or may be missing, the last lines start with `# partial:` and say what, standard error repeats it, and the reply's `status` is `partial`. That is always so for an image without RTTI, or with some tables listed that have none: nothing says that all of them were found. `complete` means that everything in data that code does not write and that may be a table or a slot was listed or is none for certain.

Two things cannot be seen or counted, whatever the status, in an image whose symbols do not state the sizes of its tables: a table without RTTI that holds only zeros, and a table without RTTI or other function addresses right after a table, when no code or data refers to them (they are then listed as `inferred` slots of the table before them). A function address stored directly before a text in use, or a number that reads like one, can be listed as the last slot of a table, too. For such an image the last line, `# note:`, says so, standard error and `not_seen` in the reply repeat it, and so does `zword vtables --help`. A table ends at any address that a symbol, a pointer in data or code uses as the start of something, unless its own symbol states its size.

Where only code or a pointer in data uses that address, and a function address stands there, the end is not certain: for `array[i - 1]` a compiler can take the address of `array - 8`, which is the last slot of a table right before the array. Code can also read a slot straight from its table. Each reference counts: an address that is loaded, any operand that reads, writes, calls or jumps through the word, and one of a register and a constant. The end is also not certain where the word behind the slots is no header of a listed table, no type information, not named by a symbol and no text of four characters or more that is in use: it can be the second word of a structure whose first one is a function, also when code or data refers to it, and so can the last slots listed be part of other data. The same holds where code adds a number to the address of the table. The rows of such a table say `unsure` in `table_end`, and the status is `partial`. The function addresses behind it, up to the next word that is none, the next listed table, the next symbol or the end of the section, are more slots of this table, or another table without RTTI or an array. A `# partial:` line and `possible_slots` in the reply count them; `--inferred` lists them with the entry `possible`. The same data can be listed once more as a table with the source `pointer_store`.

Other function addresses in data that code does not write may be an array of functions as well as a vtable (a second table of an object without RTTI, or the table of an object that is in data from the start, looks the same). In an ELF image that is so only behind what can be a table's header, and data that a symbol names as something else does not count. Tables without RTTI in a section that the program can write (`/MERGE:.rdata=.data`) are among them. Such data is not listed: the last `# partial:` line and `left_out` in the reply count it, and `--inferred` lists it with the source `pointer_store`. In an image that is not x86-64 every table without RTTI and symbol is counted there.

Without a sized symbol, zeros after the last function may be the destructors of an abstract class or other data, and before the next table of a class with a virtual base they may also be offsets. The table then ends before them. Zeros before the first function can be read in two ways too: where no address in use says where the table starts, it is listed from its first function with `entry` `inferred`, and a `# partial:` line counts such tables. Zeros that may be slots, and a word bound to a symbol that does not say whether it is a function, are not listed, and a `# partial:` line counts the tables. Names up to 64 KiB are read.

Tables without one slot have no line; they are counted on standard error, or in the reply (`tables_without_slots`). In an image that the loader can move, a number that equals a code address is not a slot unless a relocation writes it.

## Work from Ghidra and IDA

```text
zword interop-import <path-or-id> <file> [--format idc|map|ghidra_xml|symbols|csv] [--dry-run] [--types apply|text]
        [--image-base HEX] [--on-conflict keep|overwrite] [--allow-other-binary] [--keep-observed] [--by user|agent]
zword interop-export <path-or-id> --format idapython|ghidra_script|map|symbols|csv [--out FILE]
```

`interop-import` reads a Ghidra XML export, an IDA `.idc` or `.map`, an `nm`-style list or CSV into the binary's saved annotations as one revision. It executes nothing it reads and reads no project database. The reply states the address move from the file's image base to zword's (`addresses`), checks that the file belongs to the binary (`verification`; a file of another binary is `rejected`), and counts what was read, written and skipped with examples. Every entry carries the author `import:<format>:<first 16 hex digits of the file's SHA-256>`, and answers show it: an imported name or comment has `name_source` or `comment_source: "imported"` with `name_origin` or `comment_origin`, so it differs from one typed with `annotate` and from anything zword observed or inferred. From an `nm -S` list it also keeps the size of each `_ZTV` or `_ZTC` data symbol as a `vtable_size` annotation, which lets the class layer read that vtable group to its size; a `this` proven through one says `proven given annotation`.

With `--types apply` (the default), a function prototype whose every type is known is also saved as a `type.function_signature` with `source: "imported"`, `from` and `origin` (format and file SHA-256), and `decompile` applies it at read time like a declared signature. A type name is known when the saved types or the built-in library define it, when it is one of Ghidra's fixed-size scalar names (`uint`, `longlong`, `undefined8`), or when the file defines it as a typedef or structure; those typedefs are saved with the same source. Every other prototype stays text (`interop.prototype`) and is counted under `skipped`: `type_unknown`, `type_unparsed`, `type_placeholder` (only `undefined` types), `type_no_function` (zword has no function there), or `type_kept` (the function has a declared or debug-info signature, which an import never replaces). `types.prototypes` in the reply gives `stated`, `promoted` and `kept_as_text`. `--types text` promotes nothing.

`interop-export` renders the annotations as a Ghidra Java script, an IDAPython script, a map, a symbol list or CSV. Types with `source: "imported"` are not written in zword's rendering; the text the other tool stated goes back instead. The IDA formats are tested as text only; IDA was not run. [Coming from Ghidra or IDA](coming-from-ghidra.md) explains the exchange workflow.

## Carry annotations to the next build

```text
zword annotations-carry <old-path-or-id> <new-path-or-id> [--dry-run] [--no-names]
        [--list carried|check|not_carried|already_there] [--reason R] [--kind K] [--offset N] [--limit N]
```

`annotations-carry` brings what was saved about an old build to a new build of the same program, through the function matches of `diff`, as one revision of the new build. Every entry keeps its `by`, `author` and time; the revision's own entries carry the author `carry:<first 16 digits of the old ID>`. It never replaces an entry of the new build, and running it again changes nothing.

| Entry | Carried | Carried, needs a check | Not carried |
| --- | --- | --- | --- |
| Names, comments, signatures and prototypes of a function | identical code, and a name of the function's own in both builds (below) | the function changed, or its code is the same and only its structure says that it is the one | no match, or one that only the order in the image, a caller or likeness suggests |
| Comments on an instruction, names and types of variables | as above, at the same instruction or variable | same code, something not proven | the function changed, or the variable is not in the same places of the new pseudocode |
| Types you declared, notes, tags | always | a note that names an address of the old image | the new build has another value |
| Names and types of globals and other data | a name of its own in both builds, of the same size where the file has one, and a matched function that reads or writes it there | the matched functions that use it, or the class of a virtual table, say where it is | no matched function uses it, or they do not agree |
| Vtable sizes | | the table of the class has as many slots in both builds | the table changed, or is not found |
| The function a call goes to | the call and the function each have their place without a mark | the weaker of the two has one | either has no place |
| Patches, what a debug file gave | | | always |

Code proves no function, even if no other one has it. One member or enumeration value inserted gives a function the code its neighbour had, and a size or a count decides which functions it calls and how often. A name in both builds does not prove it either: the compiler numbers lambdas and the copies it makes in the order they come, and a static function of one file can have the name of one in another. A function is carried unmarked only if its code is the same and one name of all these kinds is on it in both builds:

- an export, or a symbol of global or weak binding, or the import a stub jumps to. A symbol of hidden visibility becomes a local one when a library is linked, and does not count;
- no other address in either file has it;
- a plain identifier, or a mangled C++ name (GCC's or MSVC's) made of nothing but these parts: names of namespaces, classes, enums and functions, constructors, destructors and operators; builtin types, and pointers, references, const and volatile, function and member pointers of listed types; template arguments that are types (GCC); references back to a part of the same name; the short names of the standard library and its tag `cxx11`.

A name with any other part is no proof: a value, number or expression as a template argument (an enumerator is written as its number there), an array with its length, a lambda or type without a name, a class of a function, a namespace without a name, `decltype`, `auto`, an expanded pack, a thunk, `noexcept` in a type, or a form that is not known here. Neither is one with a `.` or `$`, so no MSVC template.

Names that a macro (`__COUNTER__`) or a code generator numbers cannot be recognised: they look like any other, are carried unmarked, and can be on another function when one was added. Look at the names of generated code yourself.

A name proves the signature, not what a `typedef` in it stood for: if the overloads of a function take typedefs of builtin types that all widen in one release (`short` to `int`, `int` to `long`), one of them gets the name another one had, and that name is carried unmarked if the code is the same.

So most names of a stripped build come with a mark. `reason` says what is missing, and `reason_texts` what it means. Of what is carried with a mark, `check_levels` counts two levels.

`likely`: the code is the same, nothing else asks for a look, and one of these tells the function from every function of similar shape:

- the texts, imports, class tables, likely functions and rare constants (hashes, fractions) it refers to, or a large control flow unlike any other. Nothing may call it in either build, or a likely function must call it in both;
- a likely caller that refers to matched functions in all the same places;
- its virtual table slot or its place in the image, between likely functions.

The reason is `proven_by_structure`, `name_is_no_proof` where both builds show the same name but not one of those above (then nothing else need prove it), or `marked_functions_prove_it` where functions that are marked for something else are part of the proof. A `likely` name can be wrong: functions that differ only by numbers can be mistaken for each other when a size or a count changes between the builds. In an independent test on 8 pairs of real builds none of 7,915 such or unmarked names was wrong; in generated programs about 1 in 60,000 was. Programs written to mislead it do mislead it.

Data has no code of its own. It is where the functions that use it say: the operand of a matched function names the same thing in both builds. If the functions that read or write an address (or call through it) are proven, and every use in every matched function agrees, the entry is `likely` (`proven_by_uses`), as are a name of its own that nothing uses (`name_without_use`) and a type of an object with a name of its own where the files do not show its size (`size_not_shown`: an export of a PE file has none). So is a virtual table (`proven_by_class`) if the name of its class is no local one and has no unnamed namespace or other part that is not listed, it is the only table of that name in both builds, with as many slots, and no function in a slot is matched to one that is not in that slot; otherwise the uses decide, or it is `check` (`class_table_changed`). It is `check` where the uses do not agree, or lead to a place that another address of the old build has, or a matched function that changed uses another place where it used this one (`uses_disagree`: split, joined or exchanged, with the other places in `candidates`); where it changed places with one near it, however the code reaches them (`order_changed`); where only its address is taken or indexed (`only_address_taken`: it can be the end of the object before it); where only marked functions use it (`used_by_marked_functions`); and where its size changed, or whether it is constant, or its text (`global_changed`). `uses` counts the functions: those with the same instructions, and under `changed_functions` the other matched ones that use the place `here`, another one `elsewhere`, or do not show which (`not_readable`). A type whose members are used at other offsets gets `shifted_members`, as for functions. If a new version uses a new variable everywhere in place of the old one, nothing in the code says so: such an entry is `likely` and wrong.

For the function of a call, `target` has the old and new function and what is missing. It is marked (`call_target_moved_in_table`) if the function is in another slot of a virtual table now.

`check`: everything else. That includes a function where a matched one takes the address of, or calls, only the old or only the new one, and a `likely` entry with a second reason to look (`also`), such as a text that names an old address.

`counts` sums to the number of the old build's entries. `rows` pages the entries that need a check or were not carried, or those of `--list`.

What needs a check or was not carried also gets an entry of kind `carry.review` in the new build, which stays until somebody looks at it (what a debug file gave has one for the file). It holds the reason, the kind, old address and value, the author, and the new function or the candidates where known. A type gets one where functions that use it read its members at other offsets (`shifted_members`), and so does what uses the type.

```text
zword annotations-review <path-or-id> [--level likely|check] [--reason R] [--kind K] [--address A] [--state open|closed|all] [--offset N] [--limit N]
zword annotations-review <path-or-id> --close <key> | --reopen <key>
zword annotations-review <path-or-id> --close-likely <old-id> | --reopen-likely <revision>
```

`--address` takes an address of either build. A closed entry stays closed when the carry is repeated, unless the old build's value changed. `decompile` of a function with open entries says so in `review` and in one comment line. The next carry, from this build to a later one, takes the open entries along (`open_entries_taken_along`), and replaces those whose value changed since. One that is closed in this build later, or whose annotation gets its place, is closed or removed in the later build when the carry is repeated (`entries_answered_in_the_old_build`). One that is opened again in this build is open again there too (`not_checked_in_the_old_build`).

The list says the `level` of each entry (one of an earlier version without a level is `check`) and counts the open ones per level (`open_levels`) and per old build (`open_by_old_binary`). `--close-likely` with the ID of an old build closes all open `likely` entries carried from it without a look at each: use it only if you accept that a few of the names can be wrong. It writes one revision, never closes a `check` entry, and `--reopen-likely` with that revision opens the same entries again. Close them before you carry on to the next build: what is still open there is `check` in the next one, and a closed entry is carried like any other.

## Build

```text
cargo build --release
cargo test
```

zword is implemented in Rust. File inputs are treated as untrusted, and analysis must enforce explicit resource limits.

## Local release candidates

The [beta quickstart](quickstart.md) covers checksum verification, installation, and a complete MCP session using the portable Windows and Linux x86-64 archives.

To create an archive, build `zword` and `zword-mcp` for one host. The notice generator needs Python 3 and the `rust-docs` component for the Rust toolchain that built the executables. Generate the notices with that toolchain active and the same checkout, lockfile, Rust target, and Cargo features. Run the packer from that checkout and use the beta label associated with the build. For a default-feature Linux x86-64 build, run the following commands.

```text
rustup component add rust-docs
python3 scripts/generate-third-party-notices.py --target x86_64-unknown-linux-gnu --output target/release/THIRD-PARTY-NOTICES.txt
cargo run --locked --release --bin zword-release -- --target linux-x86_64 --bin-dir target/release --out-dir target/dist --label beta.2 --third-party-notices target/release/THIRD-PARTY-NOTICES.txt
```

For Windows x86-64, use `python` and the Rust target that built the executables (`x86_64-pc-windows-msvc` or `x86_64-pc-windows-gnu`) with the generator. Pass `--target windows-x86_64` to the packer. The packer checks the binary headers, the GNU symbol requirements of Linux dynamic builds, and the target and lockfile recorded in the notices. It records `LICENSE` and `THIRD-PARTY-NOTICES.txt` in the internal manifest and checksums, writes fixed ZIP metadata, and emits the archive with its SHA-256 sidecar in a new candidate directory.

## MCP headless mode

`zword-mcp setup` adds a stdio entry for this server to the Claude Code, Claude Desktop and Cursor configurations it finds, creating a store and an import root; `--print` is a dry run, and an existing entry is replaced only with `--force`. See the [one-step setup](quickstart-agents.md#one-step-setup).

Build and run the shared local server:

```text
cargo run --release --bin zword-mcp -- --listen 127.0.0.1:8765 --jobs 6 --sweep-jobs 5 --store .zword --import-root /path/to/artifacts
```

Point each local agent at `http://127.0.0.1:8765/mcp` using Streamable HTTP, with the header `Authorization: Bearer TOKEN`. The server prints a new token to standard error at start-up. To choose it, set `ZWORD_MCP_HTTP_TOKEN`, or on Unix put 32 to 512 printable characters in a regular file with no group or other access (for example, `chmod 600 FILE`) and pass `--http-token-file FILE`. Windows token files are currently refused because their ACLs are not verified; use the environment variable or a generated token there. A request without the token is answered 401; a request with a foreign `Origin` (a web page) or another `Host` is answered 403. The agents share one content-addressed store and can reuse the same binary, graph, and decompilation IDs. The server coalesces identical in-flight analysis, decompilation, and sweep preparation requests. The HTTP listener accepts loopback addresses only.

Server options that decide what clients may do (all off or empty by default; a client cannot change them):

| Option | Effect |
| --- | --- |
| `--import-root DIR` | Clients can open files under `DIR` by path. Repeat it for several directories (for example the samples and a directory of extracted members): a path is admitted when it resolves inside any of them, tried in the order given, each with the same confinement rules (no `..` out of a root, no link out of it, also not into another root), and a refusal names every root. Without it no tool opens a file by path (binary IDs of the store still work). Everything under every root is readable and searchable by every client: give directories that hold only the files to analyse. The store is never readable through any of them. There is deliberately no per-call way to admit another path: an agent's arguments can be steered by text inside a sample, so only the operator's command line widens what is readable. |
| `--enable-debugger` | Turns the `debug_*` tools on. They run, modify and kill live processes. |
| `--debug-profile NAME=JSON-ARRAY` | A debug server command clients may start by `NAME`, for example `gdb=["/usr/bin/gdbserver","-","/abs/samples/prog"]`: the exact argument vector, an absolute program (checked at start-up, `PATH` is never searched), no shell, a minimal environment. Repeatable; `--debug-profiles-file FILE` reads a JSON object of them. The old `ZWORD_DEBUG_COMMANDS` variable is ignored and a `pipe` argument is refused. |
| `--debug-socket-dir DIR` | The one directory whose Unix-domain sockets `debug_open` may connect to, by file name. |
| `--patch-output-dir DIR` | Turns `patch_write` on. Patched copies are new files in `DIR` only (outside the store, not a dot-directory), mode 0600, named by a plain file name. On Windows the experimental writer's variable is needed as well. |
| `--http-token-file FILE` | On Unix, read the bearer token of `--listen` from a regular file with no group or other access. Currently refused on Windows; use `ZWORD_MCP_HTTP_TOKEN` or the generated token. |
| `--hydrate-received` | Linux: a bootstrap wrapper at `--store` that this installation made is a writable native store; one whose capsule it did not produce is served read-only, with the capsule readers only and no import root. This option hydrates a received wrapper into a writable store instead (its records stay labelled received). `--activate-bootstrap` is the old spelling. The command line uses `ZWORD_HYDRATE_RECEIVED=1` for the same choice. |
| `--recompute-unauthenticated` | Serve no cached derived record (function index, graphs, pseudocode) from a store this installation did not write: they are computed again from the input bytes. With `ZWORD_FULL_VERIFY=1`, recommended for every store or capsule received from someone else. Replies from such a store carry `store_provenance` either way. |

Over HTTP the server answers each request on its own, so debugger connections belong to the server process (one per binary, shared by its clients) and stay open until `debug_close` or the server exits. The patch tools open inputs of at most 1 GiB.

One store is one trust domain: every client can read and change everything in it, and the `by` and `author` of an annotation are labels the caller chooses, not authentication. See `SECURITY.md`.

Set `--jobs` for the shared worker pool. Use `--sweep-jobs` for concurrent sweep slices or `--jobs-per-binary` for concurrent targeted analyses on different functions in a single binary. Sweep slices default to up to three and reserve one shared worker for other requests when `--jobs` exceeds one. Targeted analyses default to up to two per binary. Persisted reads have separate capacity. Concurrent requests for the same pinned graph or pseudocode page can share one verified read. For stdio transport, omit `--listen`.

Tool calls that may parse an input run in analysis worker processes, so a stack overflow, an allocation failure, a hang or a crash fails only that call (see [SECURITY.md](../SECURITY.md#analysis-worker-processes)). Options:

| Option | Default | Meaning |
| --- | --- | --- |
| `--workers N` | `--jobs` | Most worker processes: concurrent analysis calls. Each runs one call at a time. One starts with the server, the others when a call would otherwise wait. |
| `--worker-idle-secs S` | 120 | A worker beyond the first that is idle this long exits (not while a call or background job runs in it); 0 keeps every worker that started. |
| `--worker-memory-mb MB` | half of physical memory over the workers, 1024 to 4096 each | Memory limit per worker (Windows Job Object, Linux `RLIMIT_DATA` and cgroup v2 when delegated). On macOS this is a sampled soft bound, not a hard cap: the server checks each worker's physical footprint every 25 ms during a call (100 ms idle) and kills it once above the limit, so a worker can overshoot by what it allocates between samples. |
| `--worker-cpu-secs S` | 21600 | CPU time per worker over its life; 0 for none. |
| `--worker-stack-mb MB` | 32 | Stack of each analysis thread in a worker. |
| `--worker-deadline-secs PAIRS` | `read=300,analysis=900,long=3600` | Wall-clock deadline per call, by class; a call past it fails with reason `deadline` and its worker is replaced. `long` covers imports, sweeps, index builds, materialisation and diffs; `read` covers `read_*`, progress and job-status calls. |
| `--in-process` | off | Run every tool in the server process, as before. For debugging only. |

A worker's death returns `status: failed`, `error: worker_exited` and `reason` (`stack_overflow`, `out_of_memory`, `deadline`, `cpu_limit`, `malformed_reply`, `containment_unavailable` on macOS when a worker's memory cannot be sampled, `signal N`, `exit code N`) with the tool and the input digest. The server process keeps `debug_*`, `list_store` and `discover_tools`. HTTP sessions are scheduled fairly: a free worker goes to the waiting call of the session with the fewest calls on workers.

See [the agent workflow](agent-workflow.md) for tool ordering, pagination, and status rules, and [stating a class without symbols](stating-classes.md) for readable virtual calls in a stripped image.

The sweep-worker setting changes how much analysis can run concurrently and can change CPU, memory, and interactive latency. For a measured comparison, use a fresh store per configuration, hold the input and HTTP client count fixed, and compare wall time, process-tree CPU, peak memory, interactive latency, final sweep rows, and saved-result correctness. [Evidence status](../benchmarks/evidence-status.md)

Sweeps use ELF symbols and unwind indexes, PE64 exception directories, Mach-O function starts, and inferred call targets. Declared symbol sizes and names are discovery evidence. A sweep's `complete` count describes reachable traversal and modeled effects. Candidate confidence and unexplored ranges are reported separately. AArch64 lifting covers common scalar effects, SIMD bitwise logic, and supported single, pair, and whole-register list memory transfers. Supported CIL, JVM, Wasm, and DEX bytecode can also produce persisted pseudocode with explicit coverage. [Benchmark methods](benchmark-results.md) · [Evidence status](../benchmarks/evidence-status.md)

Call `preview_native_entry` with `{"path":"app.elf"}` to inspect the executable entry of a supported standalone ELF, PE, thin Mach-O, PS-X EXE, or Xbox XBE under the import root. The reply separates inferred pseudocode from observed file ranges, reports its coverage, and identifies the exact transient input by SHA-256. The preview defaults to 256 instructions and 64 returned lines. Use `import_artifact` and the durable function and sweep tools to produce reusable artifact pins.

Call `preview_native_function` with `{"path":"library.elf","address":"0x7110"}` to preview reachable code from a supplied preferred virtual address. The reply records the requested address, traversal coverage, boundary confidence, and verified source offsets, including for executable-only segments.

For a local Mach-O fileset, add `fileset_ordinal` to the addressed preview request. For an imported native snapshot or a selected fileset, Mach-O slice, or dyld image, provide its `binary_id` as the input selector. The reply's `sources` bind each reported `source_index` to the backing file digest.

Native call summaries preserve modeled callee-saved registers when the callee follows the inferred ABI and returns normally. Inferred call effects keep the decompilation partial. Saved IR records the assumption and SSA carries unknown definitions for tracked volatile registers, flags, and memory.

The native renderer structures verified branch diamonds and single-entry loops. It places SSA copies on their original incoming, merge, or back edges and preserves the source bytes for the controlling branches. Complex loops, shared-entry arms, and unresolved branches retain explicit CFG edges.

Saved native pseudocode lines can include inferred stack reads and writes relative to the entry stack pointer. Each record gives its width, displacement and SSA base definition. The existing memory state and source span remain available for verification.

Build a pinned reference index from the published graphs of any sweep. A target query returns direct calls, direct branches, and inferred jump table edges with their instruction bytes and graph pins. Overlapping graph evidence is retained per function. Pending candidates, indirect sites with or without table evidence, partial graphs, and unexplored bytes appear in the coverage summary.
