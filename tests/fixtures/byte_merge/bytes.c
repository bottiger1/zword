/* Byte flags and byte arguments kept in registers, for tests/onecall.rs
 * (see README.md). The images are never run. */
#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

void (*volatile bt_hook)(int);

/* A flag set in some branches and only tested afterwards: its upper bits are
 * never read. */
EXPORT void bt_once(unsigned m) {
    _Bool shown = 0;
    if (m & 1) { bt_hook(0); shown = 1; }
    if (m & 2) { if (!shown) { bt_hook(9); shown = 1; } bt_hook(1); }
    if (m & 4) { if (!shown) { bt_hook(9); shown = 1; } bt_hook(2); }
    if (m & 8) { if (!shown) bt_hook(9); bt_hook(3); }
}

/* The low byte replaced in a value that is then returned whole. */
EXPORT unsigned long long bt_keep(unsigned long long x, int c) {
    return (x & ~0xffULL) | (unsigned char)(c > 0);
}

/* The low byte replaced, then the whole value stored. */
EXPORT void bt_store(unsigned long long *p, unsigned long long x, int c) {
    unsigned long long y = x;
    if (c) y = (y & ~0xffULL) | 1;
    *p = y;
}

/* A byte merged on one path, a wide value on the other, then only the low
 * byte read. */
EXPORT int bt_join(unsigned long long x, int c) {
    unsigned long long y = x * 3;
    if (c) { bt_hook(c); y = (y & ~0xffULL) | 1; }
    return (unsigned char)y == 1 ? 5 : 7;
}


/* A flag set in a loop next to a counter, then only tested. */
EXPORT int bt_scan(const int *p, int n, int k) {
    _Bool hit = 0;
    for (int i = 0; i < n; i++) {
        if (p[i] == k) { bt_hook(i); hit = 1; }
    }
    return hit ? 3 : 4;
}

void (*volatile bt_flag)(int *, _Bool);

/* A bool argument from a comparison. */
EXPORT void bt_pass(int *p, long long k) { bt_flag(p, *p > k); }

/* A bool argument after a call. */
EXPORT void bt_after(int *p, int k) { bt_hook(k); bt_flag(p, k != 0); }


/* A flag set in a loop that calls, kept across a later call. */
EXPORT int bt_across(const int *p, int n) {
    _Bool hit = 0;
    for (int i = 0; i < n; i++) {
        if (p[i] == 3) { bt_hook(i); hit = 1; }
    }
    bt_hook(n);
    return hit ? 8 : 6;
}

int _fltused = 0;
