/* A shared library mapped from address 0 whose code compares with a
   number that is also a mapped address: a large read-only table makes
   0x2000 fall inside the image. -DEDIT_bound changes the other test on
   the same line. */
#define KEEP __attribute__((noinline, visibility("default")))

static const unsigned char table[0x4000] = {1, 2, 3};

KEEP int t_bound(int n) {
#ifdef EDIT_bound
    if (n <= 0x2000 && n != 9)
#else
    if (n <= 0x2000 && n != 7)
#endif
        return table[n];
    return -1;
}
