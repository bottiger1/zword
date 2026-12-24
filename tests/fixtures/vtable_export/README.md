# vtable_export

Built by `build.sh`: the ELF images with g++ 13.3, `-O2 -fPIC
-ffunction-sections -fdata-sections`, hidden visibility, gold, local symbols
left out with `-x`; the PE image with MSVC `cl /Od /GS- /GR- /MD /LD`.

| File | Source | SHA-256 |
| --- | --- | --- |
| `ends.so` | `ends.cpp` | `c7b00fb76155a9403914114e296a02921fbea9ded771b6328688d0540d86c286` |
| `slots.so` | `slots.cpp` | `0117e7fe626d5baf6e38b4bc03cb32346b484529bfe1ed0f2bc714487ab8d050` |
| `slots-stripped.so` | `slots.cpp`, `-s` | `ccabbcc7d3e20aff03aa6b34044c255dcbb4c5b753ef578859f6bd9ece6d3613` |
| `slots-nortti.so` | `slots.cpp`, `-fno-rtti` | `28c52a898a133145efb325515f2cde979b8314fd361adfcd8554d796a65f02cf` |
| `arrays.so` | `arrays.cpp`, `-fno-rtti -s` | `1e4de4c3156b1a3b825b8978ced5764cb54255e830a93807ee00109ee55ac787` |
| `arrays.dll` | `arrays.cpp` | `cc0ae8fb42f1a2ca9d5f4b9ca13ea9a2b0484a080d298bd88f3640be74e1c926` |
| `names.dll` | `names.cpp`, `/O2 /GR` | `20f4647064eb0fb67bc976524abfee500b43433fd478cc92247fc43d0bc1d603` |
| `zeros-nortti.so` | `zeros.cpp`, `-fno-rtti` | `ecb377449ccd3225cd690406462c5c02f8992916866f0c69e10a5b020aec0da2` |
| `parts.so` | `parts.cpp` twice, one part `-fno-rtti`, `-s` | `9c37f33727c3529197460bf331e47fab9238b7ecbec1b181bf3c42cbea64e09c` |
| `parts.dll` | `parts.cpp` twice, `/O2`, one part `/GR-` | `60a710b45bc94e061c591e07cc9a5bf003908946265d74a5ce431fa47f417a5b` |
| `stream.so` | `stream.cpp` | `91a018d4cc22cf3aaf992efe2d76962f4511ee7a5131ea8fe4af24689bc4d810` |
| `inside.so` | `inside.cpp` | `c74dfb1ac990b2af879f1915b42c814a8664dd302e0d8dd22b51da5b00a52d32` |
| `biased-0.so` | `biased.cpp` twice, `-DFIRST=0`, stripped | `a1bf74524516ca9e8c085207fb738dcc05b860a81b5c4ba49ba0515b2363351b` |
| `biased-1.so` | the same with `-DFIRST=1` | `efe2b043928244fc5727fb0e47f8ab505c6b2d9eb65c51d676390dfbc242a296` |
| `next.dll` | `next.cpp` twice, `/O2`, part 2 `/GR-` | `0299d6eafdd802d270c9e320299d87c6c65eeff1ede3a984fe762bb9adfef02d` |
| `merged.dll` | the same with `/DMADE` and `/MERGE:.rdata=.data` | `549fb84bfb8323586159d90728405153e386a52742bd3ce17fb6d5316e8a3a5b` |
| `indexed.dll` | `indexed.cpp` twice, `/O2 /GR` | `a980270e7dccde87c4b2df8f00130cb9ce68b56d5b30240bbae0923936e300d7` |
| `beside-HOOK.so` | `beside.cpp` in three parts, `-DHOOK`, stripped | `3358de448bff292e7b3c205084818bc08e1a2d9d3befff2aa10da11edcd9e978` |
| `beside-PAIRS.so` | `beside.cpp` in three parts, `-DPAIRS`, stripped | `3fdac4e295f94b0d45d4a26beae3bcb031ce1932ea74e80e40ffba57fe510fe3` |
| `beside-HOOK.dll` | `beside.cpp` in three parts, `-DHOOK`, `/O2 /GR` | `7cf97ead40b83c17e5b3787c5d79475e7ebc1d8904347a31d2e69c52fb8db2b8` |
| `beside-PAIRS.dll` | `beside.cpp` in three parts, `-DPAIRS`, `/O2 /GR` | `3f881d71195f116aa8525e664733bfce04d8aa42953a686812a80a1db72992b5` |
| `beside-NODE.so` | `beside.cpp` in three parts, `-DNODE`, stripped | `511888bb966d2849f7be1f37c6e0e6188a0d415e9a482b60d3ddd7cbbfaf3d0e` |
| `beside-NODE.dll` | `beside.cpp` in three parts, `-DNODE`, `/O2 /GR` | `acdc0dc641e181535766022e2de5740af6649cac386e99775c60c1ace8503c72` |

`ends.cpp`:

- `Here` derives from `Both` of another library and inherits its overriders
  of the second base: the first two entries of `Here`'s second table are
  `_ZThn16_...` thunks that the loader binds by name.
- The static array `steps`, two function addresses without a symbol,
  follows `U`'s vtable, and code refers only to its second entry. Only the
  size of `_ZTV1U` (32 bytes: two header words, two functions) says that
  the word after `U::u2` is none of `U`'s slots.

`slots.cpp`:

- Nothing defines the destructor of the abstract class `Task`, so the last
  two of its four slots are zeros.
- `Task::cost`, `Sink::put` and `Middle::last` have symbols longer than 1024
  bytes. The relocations of the last two name them.
- `Middle` is in another library and has a virtual base. `Own`'s
  construction table for it (`_ZTC3Own0_6Middle`) points to a typeinfo that
  the loader binds by name, and so do its slots. The symbol of
  `Middle::label` is `plain_label`, which does not say that it is a function.
- With gold the ELF header is in the segment of the code: a zero word is an
  address in an executable segment.

`names.cpp`: the type descriptor of `Handler<...>` has a name longer than
1024 bytes.

`arrays.cpp`: `make_shape` stores the table of `Shape` at the start of a new
object. `plan` stores the address of the array `steps` in the second field of
an object, and without optimization `walk` keeps that of `others` on the
stack. Both arrays look like tables without type information.

`zeros.cpp`, without type information:

- `Used` and `Kept` have a virtual base at offset 0, so two offsets, the
  offset to the top and the typeinfo are four zeros before their only
  function. Their tables of tables hold the address of the first slot.
- `Bare` starts with the two entries of a destructor that nothing needs:
  four zeros, two of which are slots, and no address says so.

`parts.cpp`: one part without type information (`Local`, whose one object is
on the stack, and `Fixed`, whose one object is in data and holds the table's
address from the start), one with it (`Typed`). In `parts.so` the list of
functions the loader calls follows the tables without a gap.

`stream.cpp`: the construction tables of `Pipe` for the bases of its stream
hold only zeros, and their typeinfo is another library's.

`next.cpp`: in `next.dll` the table of `Next` (no type information) follows
that of `Typed` without a gap, and only `object`, in the writable data, holds
its address. In `merged.dll` all constants are in a section the program can
write.

`inside.cpp`: a pointer in data to the second entry of `Typed`'s table. The
symbol of the table says that the entry belongs to it.

`biased.cpp`: an array follows the table of `Typed` without a gap. In
`biased-1.so` code counts its elements from 1, so it takes the address eight
bytes before the array: that of the last slot of `Typed`. In `biased-0.so` it
takes the address of the array.

`indexed.cpp`: an array of three functions follows the table of `Typed`, which
has one. Code refers to the array only as the address of the image plus a
distance plus a number.

`beside.cpp`: constant data follows the table of `Typed`, which has two
functions. With `HOOK` it is one function pointer that code calls where it
stands. With `PAIRS` it is two pairs of a function and a number, and code only
uses the second one. With `NODE` it is a function and a list node: a list in
writable data points to the node, and code finds the function from there.
