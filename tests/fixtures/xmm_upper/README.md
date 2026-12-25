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

`vectors.c` adds lanes above the returned low lane that no scalar code is
proven to have left, built with gcc 13.3, zig cc 0.17.1 and cl 19.50
(reproducible):

| file | sha256 |
|---|---|
| vectors_gcc.so | cf42a4fb076d43e3d4ec2431d545d663db7e79ae2d62e4c5a75960ee8408c672 |
| vectors_clang.so | e8e19b2886ee8fbd95f53be4214c3703ac31dd3f2ae77bba41a4c32870f21ada |
| vectors_cl.dll | 393693f7beff390ea4d30fb1ef0418da6a0ec01997bdbc2ca5a4adb73af5bab5 |

| function | gcc | clang | cl |
|---|---|---|---|
| xv_filled | 0x1030 | 0x1950 | 0x180001070 |
| xv_parts | 0x1070 | 0x1980 | 0x1800010e0 |
| xv_global | 0x1100 | 0x1a00 | 0x1800010b0 |
| xv_table | 0x1120 | 0x1a20 | 0x180001200 |
| xv_const | 0x1150 | 0x1a40 | 0x180001030 |
| xv_far | 0x1170 | 0x1a60 | 0x180001050 |
| xv_and | 0x1190 | 0x1a80 | 0x180001000 |
| xv_unpack | 0x11b0 | 0x1aa0 | 0x180001230 |
| xv_negate | 0x11d0 | 0x1ac0 | 0x1800010d0 |
| xv_twice | 0x11e0 | 0x1ad0 | 0x180001220 |
| xv_set_consts | 0x1200 | 0x1b00 | 0x1800011d0 |
| xv_set_calls | 0x1220 | 0x1b20 | 0x180001160 |
| xv_set_entry | 0x1280 | 0x1b70 | 0x1800011f0 |

`xv_filled` to `xv_unpack` return a scalar written over lanes that are a
vector's: a slot a callee writes through its address, four floats put
together, writable data, a table of vectors indexed at run time (gcc and
clang index it in a way the text leaves unknown), a vector constant, a
field 64 KiB past a pointer, a bitwise operation of two loaded vectors
and an interleave of two. `xv_set_consts`, `xv_set_calls` and
`xv_set_entry` put constants, call results and an argument above the low
lane. The text shows the register whole. `xv_negate` (a sign mask) and
`xv_twice` stay the float with the assumption: `xv_caller` hands
`xv_twice` a register with a vector's lanes above its argument, and they
pass through to its result, but a `float` parameter's upper lanes are
unspecified under both conventions and no C code reads them.

`masks.c` (gcc 13.3 with `-mssse3`, cl 19.50 with `/Oi`):

| file | sha256 |
|---|---|
| masks_gcc.so | 583da87cb2ac3d5cbe04fc24dfc411c492176b2b990c98bc931009392d62f4c1 |
| masks_cl.dll | d4626fd86214f4496c456684480987efe5e859a8f02c0b4b8dd56260d92ef386 |

| function | gcc | cl |
|---|---|---|
| xm_or1 | 0x1000 | 0x180001030 |
| xm_xor2 | 0x1020 | 0x180001060 |
| xm_and_q | 0x1050 | 0x180001000 |
| xm_q | 0x1070 | 0x180001050 |
| xm_lpi | 0x1090 | 0x180001020 |
| xs_neg | 0x10b0 | 0x180001090 |
| xs_negd | 0x10d0 | 0x1800010a0 |
| xs_fabs | 0x10f0 | 0x180001080 |

`xm_and_q`, `xm_q` and `xm_lpi` load 64 bits (`movq`, `movlps`) under a
float lane: the half above it is a second float. `xm_or1` and `xm_xor2`
set or flip lanes with 1.0f and 2.0f in every lane (cl loads them from a
16-byte pool; gcc broadcasts them). The text shows the register whole.
The `xs_` functions return scalars made with a sign-bit or absolute mask
(or none) and stay a `float` or `double`.

`nots.c` (gcc 13.3 with `-msse2`, cl 19.50 with `/Oi`):

| file | sha256 |
|---|---|
| nots_gcc.so | 89ad68c473baae82ed44ea56f75cbe08471e004c2505f7316d84e191e2ea8c97 |
| nots_cl.dll | 6f52453b4819de5e38d51780d408c41430fd5b533959ad6ed1c05328e4f4f4ea |

| function | gcc | cl |
|---|---|---|
| xn_not | 0x1000 | 0x1800010a0 |
| xn_notm | 0x1020 | 0x180001140 |
| xn_notl | 0x1040 | 0x180001130 |
| xn_andn | 0x1050 | 0x180001000 |
| xn_hi | 0x1070 | 0x180001040 |
| xn_not_add | 0x1090 | 0x1800010c0 |
| xn_not_sqrt | 0x10b0 | 0x180001100 |
| xn_not_mul | 0x10d0 | 0x1800010e0 |
| xn_noti | 0x10f0 | 0x180001120 |
| xn_sel | 0x1110 | 0x180001160 |
| xn_clamp | 0x1130 | 0x180001020 |
| xn_mix | 0x1150 | 0x180001060 |
| xn_mix2 | 0x1170 | 0x180001080 |

The `xn_not` functions flip lanes known to be zero (`_mm_set_ss`,
`_mm_load_ss`, `movd`) with all ones, and `xn_hi` with all ones above
the low lane: the lanes above it are all ones, data the source returns.
cl loads the ones from a pool; gcc makes them with `pcmpeqd`, already
whole. `xn_mix` and `xn_mix2` return a loaded vector on one path and a
scalar operation on the entry vector on the other: the header is the
register whole. The text shows the register whole in each. `xn_clamp`
returns a scalar (cl selects with `andps`, `andnps` and `orps`) and
stays a `float`.

## signs.c

Built with gcc 13.3 and cl 19.50 by build.sh.

| file | sha256 |
|---|---|
| signs_gcc.so | ded996ea057fbc33d0f7f7b6a44c7a844d92e6a18e425b46d0c807f2ed98c00e |
| signs_cl.dll | a42328ff532eb5cb7cc4f3d0154a04942376367d539521d8e688057d43ec4327 |

cl negates a loaded number by flipping the sign of every lane: `xs_negf`
returns a `float`. `xs_vector` is the same code for a `double` with a caller
that reads the upper lane, and the linker makes `xs_neg` and `xs_vector` one
function: the register is shown whole. `xs_moved` stores a constant it also
multiplies by, `xs_variable` the same with a variable of the module, whose
value the text must not give, and `xs_rows` copies numbers among zeros.

## callers.c

Built with cl 19.50 by build.sh.

| file | sha256 |
|---|---|
| callers_cl.dll | 709acc5f469226b1b85bcac2cdde0ea21441349c8c6a426901aa1de70ff525c2 |

`kept` (0x180001050), `kept_double` (0x180001070), `lowered` (0x1800010b0),
`handed` (0x180001030) and `number` (0x1800010d0) flip the sign of every lane
over one loaded number. The callers of the first four use the lanes above it:
after a call that leaves XMM0 alone, moved down, or behind `between`, which
returns the vector. The caller of `number` stores it and loads another number.

## declared.cpp

Built with cl 19.50 by build.sh.

| file | sha256 |
|---|---|
| declared_cl.dll | 50fff11362e65b4b08c397a671793a4925a30b2eee4734fc6eb7d3e327fec6cf |

The exported names carry the type of the result: `converted` (0x180001000) and
`minus` (0x180001020) return a `float`, `minus_double` (0x180001040) a
`double`, `converted_lanes` (0x180001010) and `minus_lanes` (0x180001060) a
`__m128`. The callers of the first three hand the result to a function through
a pointer, which may read every lane; nothing calls the last two: the text shows
the register for the last two by their names, and for the changed signs by
their callers.

## folded.cpp

Built with cl 19.50 by build.sh.

| file | sha256 |
|---|---|
| folded_cl.dll | 3b147164773c845fac23df3c98cc8139395f963d76d0fd6646d483cee8c4c855 |

`minus` (0x180001050) and `minus_double` (0x180001060) return a number by their
exported names. The linker keeps their bodies for `minus_lanes` and
`minus_lanes_double` too, which are not exported and return the vector: `signs`
takes the sign of every lane, and `store_lanes` stores both. So do
`minus_held` (0x180001030), whose vector is read after another call,
`minus_moved` (0x180001040), of whose vector the third lane is returned, and
`minus_handed` (0x180001020), whose vector `between` hands on. `minus_fast`
(0x180001070) is a `__vectorcall` function that returns a `__m128`, and
`minus_second` (0x180001080) a `float` whose caller adds to it.
