/* Arrays indexed by what a global was before something wrote it: a call, a
 * store through a pointer that may point at it, a call in a loop or on one
 * arm. The callee is in this file and does write it. */
typedef unsigned int u32;
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport) __declspec(noinline)
#define KEPT __declspec(noinline)
#else
#define EXPORT __attribute__((visibility("default"), noinline))
#define KEPT __attribute__((noinline, noipa))
#endif

static volatile u32 other;
static u32 at;
static u32 *where = &at;
KEPT static void bump(u32 by) { at += by; other ^= by; }
EXPORT void point(u32 *to) { where = to ? to : &at; }

/* a[i] of the index read before the call. */
EXPORT u32 over_a_call(u32 k) {
    u32 a[4] = {1, k, 3, 4};
    u32 i = at & 3;
    bump(k);
    a[i] = 9;
    return a[0] + a[1] * 3 + a[2] * 5 + a[3] * 7;
}

EXPORT u32 over_a_pointer(u32 k) {
    u32 a[4] = {1, k, 3, 4};
    u32 i = at & 3;
    if (where) *where = k;
    a[i] = 9;
    return a[0] + a[1] * 3 + a[2] * 5 + a[3] * 7;
}

EXPORT u32 scaled_over_calls(u32 k) {
    u32 a[8] = {1, k, 3, 4, 5, 6, 7, 8};
    u32 i = (at & 3) * 2 + 1, j;
    bump(1);
    j = (at >> 1) & 1;
    bump(2);
    return a[i] * 3 + a[j];
}

EXPORT u32 address_over_a_call(u32 k) {
    u32 a[4] = {1, k, 3, 4};
    u32 *p = &a[at & 3];
    bump(k);
    *p = 9;
    return a[0] + a[1] * 3 + a[2] * 5 + a[3] * 7;
}

EXPORT u32 in_a_loop(u32 k) {
    u32 a[4] = {1, k, 3, 4};
    u32 i = at & 3, n;
    for (n = 0; n < k; n++) {
        a[i] += n;
        bump(n);
    }
    return a[0] + a[1] * 3 + a[2] * 5 + a[3] * 7;
}

EXPORT u32 on_one_arm(u32 k) {
    u32 a[4] = {1, k, 3, 4};
    u32 i = at & 3;
    if (k > 5) bump(k);
    a[i] = 9;
    return a[0] + a[1] * 3 + a[2] * 5 + a[3] * 7;
}

/* Nothing between: the index may stand where it is used. */
EXPORT u32 at_once(u32 k) {
    u32 a[4] = {1, k, 3, 4};
    a[k & 3] = 9;
    return a[0] + a[1] * 3 + a[2] * 5 + a[3] * 7;
}
