# typed_left

`left.cpp` built by `build.sh`: `left.dll` with `left.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `left.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `left.dll` | `9ccdf3b26466d4eabe848a21166f31432d946b3f6f6f4393f0e9d0741ef15d0f` |
| `left.pdb` | `34eef9350342430017d0c5ea35f4933fbffd77c4f672176e9e92b7576aad1e10` |
| `left.so` | `b3a962c0e3ac1fd7e3cbe5e96a53133a37091b3f61a10df327b1c09ba510b0e1` |

Functions returning nothing that leave values of several types in RAX one after another, with two
where the last value is read, and one (`/O1`) where a variable for each value has no line to be
declared in. Read by the tests
`what_a_function_returning_nothing_leaves_in_rax_is_no_value_of_a_variable` and
`values_without_a_line_to_be_declared_in_stay_one_variable`.
