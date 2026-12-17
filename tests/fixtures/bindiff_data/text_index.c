/* Builds of a DLL (MSVC x64) whose read-only tables begin with bytes
 * that read as text and a NUL, then a zero, and which code reads by index
 * from their addresses. Code or data also reaches each at its third
 * element: ti_two loads that element alone, ti_rest takes its address,
 * and ti_at, a pointer in data, holds it. Two units, the code's first
 * (TEXT_INDEX_TABLE unset), then the tables', so nothing is folded.
 *   EDIT_base: the base build.
 *   EDIT_next: the last element of each table changes. */
#ifdef EDIT_next
#define LAST 99
#else
#define LAST 86
#endif
#ifdef TEXT_INDEX_TABLE
const int ti_table[8] = {65, 0, 31, 42, 53, 64, 75, LAST};
const int ti_lea[8] = {66, 0, 32, 43, 54, 65, 76, LAST};
const int ti_ptr[8] = {67, 0, 33, 44, 55, 66, 77, LAST};
#else
#define EXPORT __declspec(dllexport) __declspec(noinline)
extern const int ti_table[8], ti_lea[8], ti_ptr[8];
EXPORT int ti_get(int i) { return ti_table[i & 7]; }
EXPORT int ti_two(void) { return ti_table[2]; }
EXPORT int ti_sum(const int *t, int n) {
    int s = 0;
    for (int i = 0; i < n; i++)
        s += t[i];
    return s;
}
EXPORT int ti_get_lea(int i) { return ti_lea[i & 7]; }
EXPORT int ti_rest(void) { return ti_sum(&ti_lea[2], 6); }
__declspec(dllexport) const int *const ti_at = &ti_ptr[2];
EXPORT int ti_get_ptr(int i) { return ti_ptr[i & 7]; }
#endif
