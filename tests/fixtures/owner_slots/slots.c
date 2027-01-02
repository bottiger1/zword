/* Parts of functions whose text has no frame structure, or has no member for
 * a byte the part names: an object in a home slot, and registers saved in
 * the part. */
typedef unsigned char u8;
typedef unsigned int u32;
typedef unsigned long long u64;
#define EXPORT __declspec(dllexport) __declspec(noinline)
#define LOCAL __declspec(noinline)

int _fltused;
volatile u64 sums[64];
volatile int level;

typedef union {
    u64 whole;
    float number;
    u32 half[2];
    u8 byte[8];
} Word;

LOCAL u64 other(u64 x) {
    sums[x & 63] ^= x * 7 + 3;
    return x * 5 + sums[(x + 1) & 63];
}

LOCAL u64 set(u64 *p, u64 v) {
    *p = v * 3 + level;
    return v ^ sums[3];
}

LOCAL void fill(u8 *p, u64 n) {
    u64 i;
    for (i = 0; i < n; i++)
        p[i] = (u8)(i * 5 + level);
}

/* `u` is in a home slot. */
EXPORT u64 home(u64 a, u64 b) {
    Word u;
    u64 i, t, w = a, x = b;
    float s;
    if (a == 3)
        return 1;
    set(&u.whole, a);
    t = u.half[1];
    s = u.number;
    for (i = 0; i < (b & 15); i++) {
        u.half[0] += (u32)other(i);
        u.byte[6] ^= (u8)t;
        s += u.number;
        t += other(u.whole);
        w ^= other(t);
        x += other(w);
        set(&u.whole, x);
    }
    return t + w + x + u.whole + (u64)s;
}

/* The loop is a part that saves two registers more. */
EXPORT u64 saves(u64 a, u64 n) {
    u8 b[24];
    u64 i, s = a, t = n, w = 1;
    if (n == 9)
        return a;
    fill(b, 24);
    for (i = 0; i < (n & 31); i++) {
        s += b[i % 24];
        t ^= other(s);
        w += other(t);
        b[i % 24] = (u8)w;
    }
    return s + t + w + b[3] + b[8];
}

int __stdcall _DllMainCRTStartup(void *module, u32 reason, void *reserved) {
    return 1;
}
