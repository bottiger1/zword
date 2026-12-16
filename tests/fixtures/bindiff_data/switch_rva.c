/* Switches MSVC x64 compiles to tables of addresses relative to the image
 * base: lea base, [__ImageBase]; mov r, [base + index * 4 + table].
 * EDIT_swap swaps which body two cases of f_sw go to, leaving the bodies
 * in place; EDIT_two sends one case of f_two, which goes through a table of
 * byte indices first, to another body; EDIT_shift
 * adds a function before the others, so every address moves. */
#ifdef EDIT_shift
__declspec(dllexport) int f_first(int a, int b) { return a * b + (a ^ b) * 7 - (b >> 2); }
#endif
__declspec(dllexport) int f_sw(int k, int a) {
    switch (k) {
    case 0: return a * 3 + 1;
#ifdef EDIT_swap
    case 2: return a ^ 0x55;
    case 1: return a - 7;
#else
    case 1: return a ^ 0x55;
    case 2: return a - 7;
#endif
    case 3: return a << 3;
    case 4: return a / 5;
    case 5: return a * a;
    case 6: return ~a;
    case 7: return a % 9;
    default: return 0;
    }
}
__declspec(dllexport) int f_two(int k, int a) {
    switch (k) {
    case 0: case 7: case 19: case 33: return a + 11;
    case 1: case 12: case 24: return a * 13;
#ifdef EDIT_two
    case 2: case 15: case 28: return a ^ 17;
    case 5: case 21: return a - 19;
#else
    case 2: case 28: return a ^ 17;
    case 5: case 15: case 21: return a - 19;
#endif
    case 9: case 30: case 36: return a | 23;
    case 3: case 26: return a & 29;
    default: return -1;
    }
}
__declspec(dllexport) int f_keep(int a) { return a * 31 + 2; }
/* The same in a function that calls, so it has unwind data. EDIT_swapc
 * swaps two of its cases as EDIT_swap does f_sw's. */
__declspec(dllexport) __declspec(noinline) int f_leaf(int a) { return a * 37 - 5; }
__declspec(dllexport) int f_call(int k, int a) {
    int r;
    switch (k) {
    case 0: r = f_leaf(a) + 1; break;
#ifdef EDIT_swapc
    case 2: r = f_leaf(a ^ 0x33); break;
    case 1: r = f_leaf(a - 9) * 3; break;
#else
    case 1: r = f_leaf(a ^ 0x33); break;
    case 2: r = f_leaf(a - 9) * 3; break;
#endif
    case 3: r = f_leaf(a << 2) - a; break;
    case 4: r = f_leaf(a / 3); break;
    case 5: r = f_leaf(a * a) + 7; break;
    default: r = 0; break;
    }
    return r + f_leaf(r);
}
