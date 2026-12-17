/* A read-only lookup table that two functions index (t_sum in a loop
 * beside a second table, which MSVC indexes from the image base) and
 * another reads one entry of (lut_b.c), so a place starts inside the
 * table. EDIT=2 changes an entry past the one lut_b.c reads. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport)
#define HIDDEN
#else
#define EXPORT
#define HIDDEN __attribute__((visibility("hidden")))
#endif
HIDDEN const unsigned char t_tab[16] = {
    3, 1, 4, 1, 5, EDIT == 2 ? 2 : 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3,
};
HIDDEN const unsigned char t_two[16] = {
    2, 7, 1, 8, 2, 8, 1, 8, 2, 8, 4, 5, 9, 0, 4, 5,
};
EXPORT int t_index(unsigned i) { return t_tab[i & 15] + 1; }
EXPORT int t_sum(const unsigned *v, int n) {
    int s = 0;
    for (int i = 0; i < n; i++)
        s += t_tab[v[i] & 15] + t_two[v[i] >> 28];
    return s;
}
