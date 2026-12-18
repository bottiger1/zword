# tail_wrap

Functions that one other function alone enters, and which of them are its
parts.

`wrap.c` builds with `build.sh` (gcc 13.3, cl 19.50), base and `-DEDIT`:

- `tw_wrap` ends in a tail jump to `tw_mix`, its only reference. In the
  cl build `tw_mix` keeps registers across a call and has an exception
  directory row of its own, not chained to `tw_wrap`'s.
- gcc moves the rare path of `tw_check` (a function with no frame) to
  `tw_check.cold`, whose unwind entry starts as a function's does; only
  `tw_check`'s conditional jump enters it.
- gcc moves the rare path of `tw_scan` (which pushes registers) to
  `tw_scan.cold`, whose unwind entry starts in the frame `tw_scan` set up.

EDIT changes `tw_mix` and the two rare paths.

`two.S` assembles with gcc and GNU as 2.42, base and `-DEDIT`: a block
`tw_two_a` and `tw_two_b` both enter (`tw_two_cold`), and a block only
`tw_one` enters (`tw_one_cold`), each with an unwind entry that starts in
the frame its enterers set up. EDIT changes only the two blocks.

`plt_tail.c` builds with gcc 13.3 and clang 16 (`-O2 -fPIC
-fcf-protection=none`, so the PLT is lazy and GNU ld writes its unwind
entry, which starts in the frame of the PLT's first push), base, `-DE1`
and `-DE2`, stripped: `pt_tail` tail-calls an import and is the same in
every build; E1 makes `pt_call` a second tail call, E2 changes a
constant of `pt_other`.

`chain.S` assembles as `two.S` does, base and `-DEDIT`: `ch_owner`
alone enters `ch_early`, `ch_early` alone enters `ch_late`, each block
with an unwind entry that starts in `ch_owner`'s frame; `ch_other` holds
the bytes of a `jmp rel32` into `ch_late` inside the 64-bit immediate of
its first instruction. EDIT changes only `ch_late`.

`sanjt.S` assembles as `two.S` does, base and `-DEDIT`, to
`sanjt_*.so`: `sj_disp` and `sj_disp3` check the index against their
table's size and jump through the table, one entry of which is `sj_cold`
(`sj_cold3`), a block with an unwind entry that starts in its function's
frame; `sj_disp2` jumps through its table, one entry of which is
`sj_cold2`, with no check. Nothing else enters any of the blocks.
`sj_san` starts with a jump over six bytes of data, the first two of which
read as a `jbe` into `sj_cold`. `sj_mid` jumps into the middle of its
block `sj_cold4`, where code jumps back to the block's start. EDIT changes
only the four blocks.

`sa_san.cc` (clang 16, `-O2 -fPIC -fsanitize=function`) and `sa_jt.c`
(gcc 13.3, `-O2 -fPIC`, base and `-DEDIT`) link, in that order, to
`sanf_*.so`: clang 16 starts the cold function `sa_c` with a jump over
its signature, whose first two bytes read as a `jbe` into
`sa_disp.cold`, the part gcc moves `sa_disp`'s rare switch cases to and
which only `sa_disp`'s jump table enters. EDIT changes one rare case.

`igoto.c` (gcc 13.3, `-O2 -fPIC -shared`, its default CET on) builds
`igoto_*.so`: `ig_run` dispatches with a computed goto, and gcc moves its
rare op blocks to `ig_run.cold`, right after `ig_owner.cold`. Only the
goto enters them. In the base build, bytes of their `mov $KEY,%edi` read
as a short jump into `ig_owner.cold`. EDIT changes KEY to bytes that read
as no jump. `ig_owner` and its part are the same bytes in both builds.
With SIZED (`igsz_*.so`), the part also reads `ig_w`, a table in
`.rodata` that only its symbol's size bounds, and its message is longer
than three characters; the layout is otherwise the same.

The `*_gcc_*.so` builds are the `*_gcc_*_n.so` builds stripped of the
symbol table: the same layout, with only the exported functions named.
Each output is reproducible.

| file | sha256 |
|---|---|
| wrap_gcc_base.so | 6701c97ce86683915508212a89ac378afc9b6e7bca8bdad77a2aeee41c2a0e07 |
| wrap_gcc_edit.so | 706561af748afc9a3ef96ec50fbd34f2f51a011a3f881a75ddb340bcc625ba03 |
| wrap_gcc_base_n.so | 991cac79cc84a81787bfbc4156341052c34eeb5c7e3a0ff8d74dd90d8d006d93 |
| wrap_gcc_edit_n.so | aa6e15f780441fbdd502916b5665a92c8894fb5ab38ceb1c358c153c6aee3232 |
| wrap_cl_base.dll | 7ef01381bf64a14302b444017ed3d36fbd24c40801fc383509a0125ff365b8a3 |
| wrap_cl_edit.dll | 797d99a96be42e892ebcf555997a19786c2e4ada1faa7dd8d002d1730ed52ac5 |
| two_gcc_base.so | 0398002e636b3fd8d3ced69d217279113b416d7ed1af9f20f1342f2a57aaeae0 |
| two_gcc_edit.so | 4da76acf305173e59feb58a37395bd0989a5ae4f31d2b13284abb318ff62e4d7 |
| two_gcc_base_n.so | 38988274ab681766ea6fdb73660d528fc6c00c59abe272b86f435896d441a712 |
| two_gcc_edit_n.so | 3aff5a130b1e2057071d42e80de52c98b587b0a85050f72ab949b69f36e01dae |
| plt_gcc_base.so | a5d1831945fe3713d4e0645c09b4ff8438af12636db5c54074d8b62d3e481b97 |
| plt_gcc_E1.so | 81975a28c6e1cac1eee3c278b5a95bb216c74440c8cbc33d483ab73e3820cd83 |
| plt_gcc_E2.so | 3ef506d5cc3ce9981cc11595f157379f01621cc0b3ad11d1c6cc89b270927071 |
| plt_clang_base.so | c8d15063273319be92d27f5d0e8b0ca75a8726f080f1d25aa39f6e2e67a4e42e |
| plt_clang_E1.so | 1119bcd530d1c50d70104623aebcfc3e016b32796b2fc34c72125d183cb53e7e |
| plt_clang_E2.so | 9a58c47bbf0d7efbf1d08b1dd89ff3113d4044e233f31b1802180215ece11bdb |
| chain_gcc_base.so | 9a24d6706b218a5d1946af14171e2da6a4c52b123b889dfe8471f225291c2ba9 |
| chain_gcc_edit.so | 9240d41a59b883719064e0f42d33691fc6b45a21c7f1bf42eb79db6ef91f18d2 |
| chain_gcc_base_n.so | 80244b05f0cc802f3fc9f43af10ae08172dfbe4a2f101ff01e2b2b3089a13879 |
| chain_gcc_edit_n.so | 4614299e7d74825afe904f10b94dcba8a3e99befdd83b74ee7cf149140325261 |
| sanjt_base.so | 1dc3a3979cf33818b9809abf252a863144887f655016ff234331aed55fb90e52 |
| sanjt_edit.so | f923d47282ecd48f81e0d7e8749f0fde0253bd5b305aae280d953d0e1236dc50 |
| sanjt_base_n.so | 22f313b5c2f7a8efcf946c1dd9a537af9a1a1b78470a0daa56f48aed6d272672 |
| sanjt_edit_n.so | f9a07721098bf8d02596557bd82d6c1dc39b4913bd256ead0a7838a9e9ad9158 |
| sanf_base.so | 8b9cec3d6dcffd9c9778c8592ac73fa10fd9f7f9a2b42c78d619885a0f61f1d6 |
| sanf_edit.so | 4e1f3b7e023a6bae158544e57135b60abc878146fe30105ea1df9e9aa49569a1 |
| sanf_base_n.so | 7d7750c3c2c505cb073360213013f49eaa24de2852e0f08e96db27d2c22a536b |
| sanf_edit_n.so | 6458bb3b2374ad62fbf05d868ca4c08c9288584a5f6a4f176b1f66e7d83b5268 |
| igoto_base.so | 645aef37b8c7b94ebb9bb6266b05651774226ed6202db159361a225bd68204e2 |
| igoto_edit.so | 1a1f43efcdb688eedbe768ec92d6e6f6856bcc35d6a2721e31443f22bd62072e |
| igoto_base_n.so | fa82e2ae01ae2b04a41bf49257bb35bf7db9f85a1f26ee6e15dff86457a7dcee |
| igoto_edit_n.so | cb9dbb9e856509d6e72f03e428b218b4023b0f5fd3d119fc27f278f30663dfd7 |
| igsz_base.so | 81c8ea6d69f3fe61714fb1e00b5c60841dd58def55e5561acaf80ba528adffae |
| igsz_edit.so | 7202505203f82afafd75fcf95433f8319c351abad699ba48424f0f6c13ff68b2 |
| igsz_base_n.so | 51d16729da7b5d3afdf158ac4a2e46d8fb66e619a9b6b5fb1acfc82ccd638553 |
| igsz_edit_n.so | 649db39af332917e2a40d0ff06fb443114cea86feb9e1fc1b74d52ff2ef474c5 |

Addresses (base):

| function | wrap gcc | wrap cl |
|---|---|---|
| tw_check | 0x10e0 | 0x180001000 |
| tw_check.cold | 0x103a | |
| tw_fail | 0x1030 | 0x180001030 |
| tw_mix | 0x1070 | 0x180001040 |
| tw_peek | 0x10f0 | 0x180001080 |
| tw_scan | 0x1100 | 0x180001090 |
| tw_scan.cold | 0x1048 | |
| tw_step | 0x1060 | 0x1800010d0 |
| tw_wrap | 0x10c0 | 0x1800010e0 |

| function | two gcc |
|---|---|
| tw_two_a | 0x1000 |
| tw_two_b | 0x1010 |
| tw_two_cold | 0x1021 |
| tw_one | 0x1030 |
| tw_one_cold | 0x1041 |

| function | chain gcc |
|---|---|
| ch_owner | 0x1000 |
| ch_other | 0x1020 |
| ch_early | 0x102e |
| ch_late | 0x1036 |

| function | plt gcc and clang |
|---|---|
| pt_tail | 0x1040 |
