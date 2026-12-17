/* Builds of a DLL (MSVC x64) holding, in a packed read-only structure, a
 * pointer at an odd offset, whose address alone code takes. The pointer
 * points K bytes into pk_lo (base) or into pk_hi (EDIT_hi), which lies
 * 0x10000 bytes after pk_lo: K is chosen so that the pointer's low bytes
 * read as one character and a NUL in both builds. The pointer changes;
 * its low bytes do not. */
#pragma pack(push, 1)
struct pk_rec {
    char tag;
    const char *at;
};
#pragma pack(pop)
extern "C" __declspec(dllexport) const char pk_lo[0x10000] = {1};
extern "C" __declspec(dllexport) const char pk_hi[0x10000] = {2};
#ifdef EDIT_hi
#define PK_TO pk_hi
#else
#define PK_TO pk_lo
#endif
extern "C" __declspec(dllexport) const pk_rec pk_rec_one = {'r', PK_TO + K};
extern "C" __declspec(dllexport) __declspec(noinline) const void *pk_take(void) {
    return &pk_rec_one.at;
}
