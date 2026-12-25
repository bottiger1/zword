// GCC sees that `record` leaves XMM0 as it is (-fipa-ra, part of -O2): its
// caller keeps `x` there over the call. `record` returns the integer it loads
// last.
#define API extern "C" __attribute__((visibility("default")))

static __attribute__((noinline)) int record(int *b, float x, int k) {
    b[k & 7] ^= 3;
    b[3] = b[4] + k;
    ((float *)b)[9] = x;
    return b[5];
}

API int compared(int *b, float x, int k) {
    int r = record(b, x, k);
    if (x > ((float *)b)[10]) b[1] = 0;
    return r + k;
}
