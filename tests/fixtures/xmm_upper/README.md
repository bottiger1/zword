# xmm_upper

What XMM0 holds above a returned low lane. `upper.c` builds with
`build.sh` (gcc 13.3, zig cc 0.17.1, cl 19.50); each output is
reproducible.

| file | sha256 |
|---|---|
| upper_gcc.so | 881c03a43be4bf29eaba557d4cb99963ee5d0d4589efd7845404c7fb31d01d4a |
| upper_clang.so | 6c1951ae15ebab845e00d112d171b0d10e15c7bfc3a02be366d0a4b3c587a214 |
| upper_cl.dll | 67e001f69aa67586926b00ad778cfd4be11b7d3a98ecb1fb58e764531cf136f3 |

Addresses (gcc / clang / cl):

| function | gcc | clang | cl |
|---|---|---|---|
| xu_merge | 0x1000 | 0x14f0 | 0x180001050 |
| xu_store | 0x1020 | 0x1510 | 0x1800010a0 |
| xu_convert | 0x1040 | 0x1530 | 0x180001020 |
| xu_merge_double | 0x1050 | 0x1540 | 0x180001070 |
| xu_lane | 0x1070 | 0x1560 | 0x180001030 |
| xu_narrow | 0x1080 | 0x1570 | 0x180001090 |
| xu_after_call | 0x10a0 | 0x1590 | 0x180001000 |

`xu_merge`, `xu_convert` and `xu_merge_double` leave lanes packed code
made above the low lane: the text shows the register whole. `xu_narrow`
(`cvtsd2ss` over a double) and `xu_after_call` (a product of a call's
result) leave what scalar code left: the text shows the float with the
assumption that its upper lanes are not shown.

`loads.c` adds wide loads under a returned low lane, built with gcc 15.2,
zig cc 0.17.1 and cl 19.50 (reproducible):

| file | sha256 |
|---|---|
| loads_gcc.so | 95473174dd145bdff39d0c6a24095d9beef5a4955f2bab06d31b68c5be1618fe |
| loads_clang.so | 482b14387fdee0558fa5b74a956e8e3f04ec6c79e1efac09f7efaedb8076f229 |
| loads_cl.dll | 8f49055249219348345d0c32c47c01a1a2e806a17c979ffc5de8098a5e31afcc |

| function | gcc | clang | cl |
|---|---|---|---|
| xl_spill | 0x1000 | 0x1400 | 0x180001030 |
| xl_loadu | 0x1040 | 0x1440 | 0x180001000 |
| xl_pool | 0x1060 | 0x1460 | 0x180001010 |

`xl_spill` keeps a packed product in a stack slot across a call and
`xl_loadu` loads vector data through a pointer: the lanes above the
returned low lane are a vector's, and the text shows the register whole.
`xl_pool` returns a float computed from a call's result and constants:
the float, with the assumption that its upper lanes are not shown.

cl keeps the product of `xl_spill` in a preserved register (`xmm6`)
across the call rather than in a stack slot.
