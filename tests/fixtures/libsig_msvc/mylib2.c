/* longer bodies so matches reach medium/high. */
static int counter;                 /* zero fill */
static int hist[16];                /* zero fill */
__declspec(noinline) int lib_count(int x) {
    counter += x;
    hist[x & 15] += counter;
    return counter * 3 + hist[(x + 1) & 15] - hist[(x + 7) & 15];
}
__declspec(noinline) int lib_mix(int x, int y) { return (x * 0x45d9f3b) ^ (y >> 3) ^ (x + y * 0x119de1f3); }
__declspec(noinline) int lib_wrap2(int x, int y) { return lib_mix(x + 3, y - 5) * 7 + lib_mix(y, x); }
