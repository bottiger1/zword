/* Linked into every test image (compiled with -ffreestanding -fno-builtin):
 * the memory functions a compiler may call for copies and fills, and the
 * PE entry point. Nothing here is tested. */
typedef unsigned long long t1_size;

#if defined(_WIN32)
#define T1_RT __declspec(dllexport)
int t1_entry(void *module, unsigned reason, void *reserved) {
    (void)module, (void)reason, (void)reserved;
    return 1;
}
#else
#define T1_RT
#endif

T1_RT void *memcpy(void *d, const void *s, t1_size n) {
    unsigned char *a = d;
    const unsigned char *b = s;
    while (n--) *a++ = *b++;
    return d;
}

T1_RT void *memmove(void *d, const void *s, t1_size n) {
    unsigned char *a = d;
    const unsigned char *b = s;
    if (a < b)
        while (n--) *a++ = *b++;
    else
        while (n--) a[n] = b[n];
    return d;
}

T1_RT void *memset(void *d, int c, t1_size n) {
    unsigned char *a = d;
    while (n--) *a++ = (unsigned char)c;
    return d;
}

T1_RT int memcmp(const void *x, const void *y, t1_size n) {
    const unsigned char *a = x, *b = y;
    for (; n; n--, a++, b++)
        if (*a != *b) return *a < *b ? -1 : 1;
    return 0;
}
