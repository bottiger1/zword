# short_strings

`strings.cpp` (with debug information) and `plain.cpp` (without), and `ends.cpp` (with), built by `build.sh` with MSVC
14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime, at `/O1` and
`/O2`. Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `strings_o1.dll` | `a1988ca3b0946a9fbaeda429d3443147f14d06d86406102ecf5c1c98866ddb26` |
| `strings_o2.dll` | `04551a4df08705f5881819b87ee0e67e75269e1a9236fc6c6236e804a5e5b7c1` |
| `strings_o1.pdb` | `ca3a73bb41b97425bf8cba76371bf3a7432a6fa906344bfcb46ec4e4394bacb2` |
| `strings_o2.pdb` | `09c08bf2cc0b0d2519e19622b96f59b46656f1d4a9316a83995b19dec511c093` |
| `ends_o1.dll` | `32e899566d502fa395eb8d7d33d48629d1da27bb99a31db664ea177242306c11` |
| `ends_o2.dll` | `72490caefc7e8e78a822bf4263d09b6e78bf42c590ac305d12a68dbed14bfbe2` |
| `ends_o1.pdb` | `5900101ff57971f2ca7a250cb862187f282abca789da5eeaf20af11949fa6585` |
| `ends_o2.pdb` | `25925969c7b20b45c5dbbabf6b3205e825c8715be45ec5f9da9ad585b517953b` |

String literals of one character or none given to `char *` parameters or in place of a null
pointer; and what has the address of one without being meant as it: the end of an array or of
another literal, a compared address, numbers, wide characters.
