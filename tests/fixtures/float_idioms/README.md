# float_idioms

`idioms.so` (x86-64 ELF) and `idioms.dll` (x86-64 PE) are built by
`build.sh` from `idioms.c` with zig 0.17.1 (`zig cc -O2 -fno-math-errno
-fvisibility=hidden`, no runtime libraries, stripped). Every function but
`entry` is written in assembly: the idioms are those of other compilers.
SHA-256 `669f5f1842361011cfd18d781920b70fe28c4bcbf187afc585284833b80a05f9`
(`idioms.so`) and
`0e7856d9c6578d024dfd4f5034f6c52e4cbab4c5f6105ad30f30c31d93f70755`
(`idioms.dll`). Neither is ever run.

The image has no floating-point compare followed by a parity test. Its
equality compare is still printed as what the code computes, true for
unordered operands too (`!islessgreater`); only `--readable` guesses `==`.
The ELF read-only
data starts at 0x1000: smaller constants are not taken for addresses. The
ELF x86 rows lift the packed conversions since IR schema 61.

| Function | ELF | PE | Code |
|---|---|---|---|
| `int_to_float` | 0x2080 | 0x180001000 | MOVD of the integer parameter, CVTDQ2PS |
| `float_to_double` | 0x2090 | 0x180001010 | MOVSS load, CVTPS2PD |
| `double_to_float` | 0x20a0 | 0x180001020 | MOVSD load, CVTPD2PS |
| `negate_float` | 0x20b0 | 0x180001030 | XORPS with a sign mask in read-only data |
| `absolute_double` | 0x20c0 | 0x180001040 | ANDPD with a magnitude mask in read-only data |
| `tenth_of` | 0x20d0 | 0x180001050 | MULSS by a constant 0.1f in read-only data |
| `equal_floats` | 0x20e0 | 0x180001060 | UCOMISS, SETE without a parity test |
| `store_truncated` | 0x20f0 | 0x180001070 | CVTTSS2SI stored as 32 bits |
| `entry` | 0x2100 | 0x180001080 | calls each; exported (ELF), the image entry (PE) |
