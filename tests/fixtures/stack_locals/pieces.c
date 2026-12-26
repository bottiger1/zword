/* Headers of code with a row of its own in the unwind table: MSVC gives the
 * loop of each function a chained unwind record, as only it needs more
 * registers (parts.c), and the end of it another. They give the registers the
 * function saved back from slots above its locals. */
typedef unsigned int u32;
typedef unsigned long long u64;
#define EXPORT __declspec(dllexport) __declspec(noinline)
u64 use(void *);
u64 down(const u32 *);
u64 other(u64);

/* Its parts read `pair[0]` and what is in registers. */
EXPORT u64 bare(u64 a, u64 b, u64 c) {
    u64 pair[9];
    u64 i, r = b, s = c, q = a * b;
    if (!b)
        return 0;
    use(pair);
    if (a < 3)
        return b;
    pair[0] = r;
    other(0);
    for (i = 0; i < a; i++) {
        r = r * 3 + other(i) + pair[0];
        s += other(r);
        q ^= other(s + q);
    }
    if (q == 9)
        pair[0] = 1;
    return down((const u32 *)pair) + pair[0] + r + s * q;
}

/* Its loop also reads `pair[3]`, which `use` wrote. */
EXPORT u64 middle(u64 a, u64 b, u64 c) {
    u64 pair[9];
    u64 i, r = b, s = c, q = a * b;
    if (!b)
        return 0;
    use(pair);
    if (a < 3)
        return b;
    pair[0] = r;
    other(0);
    for (i = 0; i < a; i++) {
        r = r * 3 + other(i) + pair[0] + pair[3];
        s += other(r);
        q ^= other(s + q);
    }
    if (q == 9)
        pair[0] = 1;
    return down((const u32 *)pair) + pair[0] + r + s * q;
}

/* Its parts read `f`, the last stack argument that is used. */
EXPORT u64 given(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g, u64 h) {
    u64 pair[2];
    u64 i, r = b, s = c, q = a * b;
    if (!b)
        return 0;
    use(pair);
    if (a < 3)
        return b;
    pair[0] = r;
    other(0);
    for (i = 0; i < a; i++) {
        r = r * 3 + other(i) + pair[0] + e;
        s += other(r);
        q ^= other(s + q);
    }
    if (q == 9)
        pair[0] = 1;
    return down((const u32 *)pair) + pair[0] + r * f + s * q;
}

/* A function that is called: its caller passes the slots it does not read. */
EXPORT u64 taken(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g, u64 h) {
    return other(a) + h;
}
EXPORT u64 gives(u64 *p) { return taken(p[0], p[1], 3, 4, 5, 6, 7, p[2]) + 1; }
