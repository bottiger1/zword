# owner_frame

`frames.c` built by `build.sh` as `frames.dll` with MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`)
under Wine with msvc-wine, with only `__chkstk` of the C runtime. Synthetic names only; never run.
SHA-256: `61a762a01852296741b4c17d045793ffff54050995f535c1a5ed11f6789629c2`.

Rows of the exception directory (`objdump -p`) that are parts of a function and use its frame:

| Range | Function | What it is | Its `rsp` below the function's entry |
|---|---|---|---|
| 0x180001079..0x1800010f8 | `indexed` | the loop | 0x58 |
| 0x1800011ed..0x1800012b5 | `loop` | the loop | 0x78 |
| 0x1800014fb..0x180001556 | `wide` | the loop | 0x17a8, which `__chkstk` touches |
