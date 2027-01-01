/* Parts of functions that use the frame of their function. MSVC gives a loop
 * that needs more registers, and code it moved, unwind rows of their own. The
 * callees are this file's, and call each other through `other`'s table so
 * that none is written into its caller. */
typedef unsigned char u8;
typedef unsigned int u32;
typedef unsigned long long u64;
#define EXPORT __declspec(dllexport) __declspec(noinline)
#define LOCAL __declspec(noinline)

int _fltused;
volatile u64 sums[64];
volatile int level;

typedef struct {
    float x, y, z;
    u32 w;
} Point;

typedef struct {
    u64 a;
    u32 b;
    u8 c[4];
    Point p;
} Record;

LOCAL u64 other(u64 x) {
    sums[x & 63] ^= x * 7 + 3;
    return x * 5 + sums[(x + 1) & 63];
}

LOCAL u64 use(void *p, u64 n) {
    u8 *b = (u8 *)p;
    u64 i;
    for (i = 0; i < n; i++)
        b[i] ^= (u8)(i * 3 + level);
    sums[n & 63] += b[0];
    return b[n / 2];
}

LOCAL u64 take(const Record *q, Point *p) {
    p->x += q->p.y;
    p->w ^= q->b;
    sums[2] += q->a;
    return p->w + q->c[2];
}

/* The loop is a part. Record and Point are two objects of the frame. */
EXPORT u64 loop(u64 a, u64 b) {
    Record q;
    Point p;
    u64 i, t = 0;
    q.a = a;
    q.b = (u32)b;
    if (a == 5)
        return 1;
    q.c[2] = 3;
    q.p.x = 1;
    q.p.y = (float)b;
    p.w = 0;
    p.x = 0;
    if (take(&q, &p) == 7)
        return 2;
    for (i = 0; i < (b & 31); i++) {
        q.p.y += p.x;
        q.c[2] = (u8)i;
        t += take(&q, &p) * other(i) + other(t);
        p.w = (u32)t;
        q.a ^= other(t + i);
    }
    return t + p.w + q.b;
}

/* An array the loop indexes, and two parts behind one test. */
EXPORT u64 indexed(u64 a, u64 b) {
    u32 v[4];
    u64 i, s = a, r = 0;
    v[0] = 1;
    v[1] = 2;
    v[2] = 3;
    v[3] = 4;
    if (!a)
        goto out;
    use(v, 16);
    if (v[1] == b)
        goto out;
    for (i = 0; i < a; i++) {
        u64 m = other(i), k = other(m), l = other(k + b), o = other(l ^ m);
        v[i & 3] += (u32)(m + k);
        r += v[(i + 1) & 3] * l + o;
        s ^= o;
    }
    v[0] = (u32)r;
    r += use(v, 16);
out:
    return r + s;
}

/* A frame __chkstk touches. */
EXPORT u64 wide(u64 a, u64 b) {
    char big[6000];
    u64 i, t = b, w = a, x = 1;
    for (i = 0; i < 64; i++)
        big[i] = (char)a;
    if (!use(big, 64))
        return 0;
    for (i = 0; i < (b & 63); i++) {
        big[i * 3] += (char)other(t);
        t += big[i];
        w ^= other(t);
        x += other(w + x);
    }
    big[5000] = (char)t;
    use(big + 5000, 8);
    return t + big[5003] + w + x;
}

int __stdcall _DllMainCRTStartup(void *module, u32 reason, void *reserved) {
    return 1;
}
