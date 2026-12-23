# lost_result

`lost.so` (x86-64 ELF with DWARF, gcc 13.3.0) and `lost.dll` with `lost.pdb`
(x64 PE, MSVC 14.50 under Wine, `/GL` and `/LTCG`) are built by `build.sh` from
`lost.c`. Neither is run.

The functions return a value of their own, or end without one, after a call of a
function that returns nothing or a `double`. The stored text gives RAX after a
call as the call's result. That is what the function returns only where the callee
overwrites RAX: a compiler that sees that it does not may keep a value there. The
last column is what the machine code has in RAX at the end.

| Function | lost.so | lost.dll | callee | in RAX at the end |
|---|---|---|---|---|
| `after_note` | 0x10e0 | 0x1800010c0 | `note` | what the caller left; MSVC inlined the call |
| `after_cold` | 0x10f0 | 0x1800010d0 | `cold` | what `cold` left |
| `after_outer` | 0x1100 | 0x1800010e0 | `outer` | what `cold` left |
| `after_through` | 0x1110 | 0x1800010f0 | `through` | what the function behind the pointer left |
| `keep_note` | 0x1130 | 0x180001100 | `note` | `index`, over the call |
| `keep_spin` | 0x1150 | 0x180001120 | `spin` | `index`: from EDX (GCC), over the jump (MSVC) |
| `keep_pool` | 0x1170 | 0x180001130 | `spin` | `p`: from RDX (GCC), over the jump (MSVC) |
| `keep_cold` | 0x1180 | 0x180001140 | `cold` | `index`, saved |
| `keep_outer` | 0x11a0 | 0x180001160 | `outer` | `index`, saved |
| `keep_through` | 0x11c0 | 0x180001180 | `through` | `index`, saved |
| `keep_early` | 0x11e0 | 0x1800011a0 | `note` | 0, or `index` over the call |
| `keep_half` | 0x1200 | 0x1800011c0 | `half` | `index`, over the call |
| `keep_unused` | 0x1220 | 0x1800011e0 | `half` | `index`, over the call |

`float.so` is `float.c`, by the same gcc. `after_double` (0x1000) declares a
`long` and ends without one: XMM0 holds the `double` it computed, RAX what the
caller left. `twice` (0x1010) returns that `double`.

SHA-256:

- `float.so` 4ba43975411ab464ab4c1c3c7cef81e0c87e97e1fe78b5d093b8dcc705995f5f
- `lost.so` 328ef3b2e9b8f5bf21d66d3342bdb58e13b68e180169544d79ce0636e7a0d1e3
- `lost.dll` 087ae6631f95152b0ca3ef541886583ec7ae9da6a6a38cbd091dd8c8a700be4e
- `lost.pdb` 6c4ed6db93241d317f05f6cb3fd4f6f20f538fd8c362211665216beabb862b1c
