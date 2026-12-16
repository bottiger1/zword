/* Switches MSVC x64 compiles with the image base kept in a register:
 * across calls in a loop (f_loop), as the index of a byte-table load
 * (f_byte), and loaded once for two switches in one function (f_two,
 * f_two2). Each edit changes only which body a case reaches, leaving the
 * bodies in place, so only a table differs: EDIT_loop (f_loop), EDIT_second
 * (f_two), EDIT_byte (f_byte) and EDIT_b (f_two2). */
__declspec(dllexport) __declspec(noinline) int g0(int a) { return a * 37 - 5; }
__declspec(dllexport) __declspec(noinline) int g1(int a) { return a * 41 + 3; }
__declspec(dllexport) __declspec(noinline) int g2(int a) { return a * 43 ^ 9; }
#if defined(EDIT_loop)
#define L1 2
#define L2 1
#else
#define L1 1
#define L2 2
#endif
/* A switch in a loop whose cases call: the base lives in a non-volatile register across calls. */
__declspec(dllexport) int f_loop(const int *k, int n) {
    int s = 0;
    for (int i = 0; i < n; i++) {
        switch (k[i]) {
        case 0: s += g0(i); break;
        case L1: s += g1(s) * 3; break;
        case L2: s += g2(i ^ s); break;
        case 3: s -= g0(s + 1); break;
        case 4: s ^= g1(i * 5); break;
        case 5: s += g2(s - i); break;
        case 6: s = g0(s) + g1(i); break;
        default: s++; break;
        }
    }
    return s;
}
/* Two switches in one function; EDIT_second swaps two cases of the second. */
__declspec(dllexport) int f_two(int k, int j, int a) {
    int r;
    switch (k) {
    case 0: r = a * 3; break; case 1: r = a ^ 5; break; case 2: r = a - 7; break;
    case 3: r = a << 2; break; case 4: r = a / 9; break; case 5: r = ~a; break;
    default: r = 0;
    }
    switch (j) {
    case 0: r += 11; break;
#ifdef EDIT_second
    case 2: r *= 13; break; case 1: r ^= 17; break;
#else
    case 1: r *= 13; break; case 2: r ^= 17; break;
#endif
    case 3: r -= 19; break; case 4: r |= 23; break; case 5: r &= 29; break;
    default: r = -r;
    }
    return r;
}
/* A two-level switch in a loop with calls; EDIT_byte moves one case value to another body. */
__declspec(dllexport) int f_byte(const int *k, int n) {
    int s = 0;
    for (int i = 0; i < n; i++) {
        switch (k[i]) {
        case 0: case 7: case 19: case 33: s += g0(i); break;
        case 1: case 12: case 24: s += g1(s); break;
#ifdef EDIT_byte
        case 2: case 15: case 28: s ^= g2(i); break;
        case 5: case 21: s -= g0(s); break;
#else
        case 2: case 28: s ^= g2(i); break;
        case 5: case 15: case 21: s -= g0(s); break;
#endif
        case 9: case 30: case 36: s |= g1(i); break;
        case 3: case 26: s &= g2(s); break;
        default: s--; break;
        }
    }
    return s;
}
__declspec(dllexport) int f_two2(int k, int j, int a) {
    int r;
    switch (k) {
    case 0: r = a * 3; break; case 1: r = a ^ 5; break; case 2: r = a - 7; break;
    case 3: r = a << 2; break; case 4: r = a / 9; break; case 5: r = ~a; break;
    default: r = 0;
    }
    switch (j) {
    case 0: case 7: case 19: case 33: return r + 11;
    case 1: case 12: case 24: return r * 13;
#ifdef EDIT_b
    case 2: case 15: case 28: return r ^ 17;
    case 5: case 21: return r - 19;
#else
    case 2: case 28: return r ^ 17;
    case 5: case 15: case 21: return r - 19;
#endif
    case 9: case 30: case 36: return r | 23;
    case 3: case 26: return r & 29;
    default: return -1;
    }
}
