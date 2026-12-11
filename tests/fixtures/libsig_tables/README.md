# libsig_tables

Data that mixes plain bytes with pointers (`tests/libsig.rs`): vtables and
tables of `{id, function}` rows. `build.sh` builds the libraries and the
programs that link them with gcc 13.3 `-O2 -fno-pie -no-pie` (programs
stripped) and cl 19.50 `/O2 /GS-`. Never run.

- `prog6.elf` and `prog6-nortti.elf` (with and without RTTI): `initB` is
  `initA`'s code storing another class's vtable, whose virtual functions
  compute other things.
- `prog8.elf`: `my_dispatch` is `lib_dispatch`'s code over a table of other
  functions; `prog8-copy.elf` holds only the copy.
- `prog9.exe`: `my_dispatch` over `{id, function}` rows of other functions
  and `my_apply` over a table of other functions, without the library code.

A copy over other functions is never exact under the library name: the
plain bytes of such data (offset-to-top, ids, padding) say nothing about
what its pointers address.

SHA-256:

`prog6-nortti.elf` `a5255173d7410003828d424faa151600c1111569d6761df10e6e004bfaf82acd`
`prog6.elf` `258047429a88f46c271ec27085697facb67419eca52950424255b9388ff450e7`
`prog8-copy.elf` `ed82b5ce596c222b7acbf6e174fd1a6448053cbb06a1354f2070f4c2474d1a77`
`prog8.elf` `19e77e2bfb77b75c5ee24705a499d5b7cbc355e38659f185bb44bc1fd1db49b2`
`prog9.exe` `e0b7b9e646d340aab3948d753e90d0a370241c89714f8cb541210f8e4d1afdf6`
`lib6-nortti.a` `ecdd805fc9587f85f1c10d5d9d078a88a050d360f9a1f35b7326d25221a8faaa`
`lib6.a` `f9566f3fde6ad3c8b77b30da26c9807860e5c1e86139e7928929859748a7767e`
`lib8.a` `2e036dbe9da69ca97f2e0da81b42c7897e08b665c29b51be0ee9e26e110c5cad`
`lib9.lib` `93165a9e4476f1274cc5eb1b0608d7fb0f7d7a0f79e8568bb198d20d4a498b98`
