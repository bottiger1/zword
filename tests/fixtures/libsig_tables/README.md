# libsig_tables

Data that mixes plain bytes with pointers (`tests/libsig.rs`): vtables and
tables of `{id, function}` rows; and a table longer than the bytes a set
records of a place; and a call the assembler resolved to a static function
of the same section, with no relocation; and an MSVC class copied under
another name; and a table of static functions whose name another object's
static function shares. `build.sh` builds the libraries and the
programs that link them with gcc 13.3 `-O2 -fno-pie -no-pie` (programs
stripped) and cl 19.50 `/O2 /GS-`. Never run.

- `prog6.elf` and `prog6-nortti.elf` (with and without RTTI): `initB` is
  `initA`'s code storing another class's vtable, whose virtual functions
  compute other things.
- `prog8.elf`: `my_dispatch` is `lib_dispatch`'s code over a table of other
  functions; `prog8-copy.elf` holds only the copy.
- `prog9.exe`: `my_dispatch` over `{id, function}` rows of other functions
  and `my_apply` over a table of other functions, without the library code.
- `prog10.elf`: `my_lookup` is `lib_lookup`'s code over a 96-byte table
  equal to the library's in its first 64 bytes; `prog10-copy.elf` holds
  only the copy.
- `prog13.elf`: `my_entry` and its static `my_helper` are `lib_entry`'s and
  `helper`'s code, the helper calling `my_ext` (another object) instead of
  `ext_a`; `prog13-copy.elf` holds only the copy. The library is built
  without `-ffunction-sections`, so `lib_entry`'s calls to `helper` have no
  relocation.
- `prog11.exe` (cl `/GR`): `B` is `A` under another name, its virtual
  functions the same code (the linker folds them); only the run-time type
  information before the vtable (complete object locator, type descriptor)
  differs. `initB` is `initA`'s code storing `B`'s vtable;
  `prog11-copy.exe` holds only the copy.
- `prog16.exe` (cl): `my_apply` is `lib_apply`'s code over a table whose
  first function is a copy of `lib16b.obj`'s static `helper` (the linker
  folds it into that one), where `lib_apply`'s table names `lib16a.obj`'s
  static `helper`; `prog16-copy.exe` holds only the copy.

A copy over other functions or other data is never exact under the library
name: the plain bytes of such data (offset-to-top, ids, padding) say nothing
about what its pointers address, and the first bytes of a table nothing
about the rest.

SHA-256:

`prog6-nortti.elf` `a5255173d7410003828d424faa151600c1111569d6761df10e6e004bfaf82acd`
`prog6.elf` `258047429a88f46c271ec27085697facb67419eca52950424255b9388ff450e7`
`prog8-copy.elf` `ed82b5ce596c222b7acbf6e174fd1a6448053cbb06a1354f2070f4c2474d1a77`
`prog8.elf` `19e77e2bfb77b75c5ee24705a499d5b7cbc355e38659f185bb44bc1fd1db49b2`
`prog10-copy.elf` `50df7e0b45f68c5695b90eb83c7a69ac63d1438746340dff281ad1acfe1e28ae`
`prog10.elf` `a47565e1d0c657ef8e93b587ab784208f5a28bc19d19eb7ca0e0a4358cd383e3`
`prog11-copy.exe` `8409902d832a9a5061dd9e274e7f0288e3b215eb59b9b8e33b6b498f7c674684`
`prog11.exe` `7627284170e34f0385e6f16c1cc3c43bf4d9f325fc8c86b3d6de3a631429ffbe`
`prog16-copy.exe` `5e3b9f287e537ec4d2743eb36d4d6377eb55cb3fcfb04178131b78424b8fecd3`
`prog16.exe` `22457ca26418a6cee8594489222da5624473fd9c39f3e91ae9bc7aa767526ec8`
`prog13-copy.elf` `bdab98ddf2c330b292b310e92409116b636805bce92463d9268c264306d742f6`
`prog13.elf` `b636fcecc4020aca6ce3c8dca87ef3cb31a6065ec4576c9bf21dbecdaf65c969`
`prog9.exe` `e0b7b9e646d340aab3948d753e90d0a370241c89714f8cb541210f8e4d1afdf6`
`lib6-nortti.a` `ecdd805fc9587f85f1c10d5d9d078a88a050d360f9a1f35b7326d25221a8faaa`
`lib6.a` `f9566f3fde6ad3c8b77b30da26c9807860e5c1e86139e7928929859748a7767e`
`lib8.a` `2e036dbe9da69ca97f2e0da81b42c7897e08b665c29b51be0ee9e26e110c5cad`
`lib10.a` `8e2415445e24931240133d439d68b241e1576249e3988d065456d514be27e8cc`
`lib11.lib` `2a83f96fb47177e1d5ece18b8c52a1f74764f6abf2d94bb755386dc4f288c8aa`
`lib16.lib` `0ac88aeb0a92e5ddb5a80ac98e9c0c77550c71f899d71f947781492fc0e8e085`
`lib13.a` `d22e4ed46516c51dfd2f78aa38e1c45d0697f3aef55f4407a74676f78b7acf78`
`lib9.lib` `93165a9e4476f1274cc5eb1b0608d7fb0f7d7a0f79e8568bb198d20d4a498b98`
