/* A plain table that looks like the head of an RTTI complete object
 * locator (MSVC): word 0 is 1 and word 5 its own address relative to the
 * image base (SELF, found by a first link), but no type descriptor
 * follows. EDIT changes the word at offset 44, which f_t reads. */
struct table {
    int sig, a, b, c, d;
    unsigned self;
    int x[6];
};
const struct table t = {1, 0, 0, 0, 0, SELF, {1, 2, 3, 4, 5, EDIT == 1 ? 6 : 7}};
__declspec(dllexport) int f_t(int i) { return ((const volatile int *)&t)[i & 15]; }
