/* Calls with stack arguments under the Microsoft x64 convention: the
 * fifth and later arguments are stored above the 32 bytes of home space.
 * Built by build.sh; the functions are kept apart (noinline) so each call
 * stays a call. */

__attribute__((noinline)) int add6(int a, int b, int c, int d, int e, int f)
{
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6;
}

/* Reads only its fifth parameter of the stack ones it is given. */
__attribute__((noinline)) int pick5(int a, int b, int c, int d, int e)
{
    return a ^ e;
}

__attribute__((noinline)) int call6(int x)
{
    return add6(x, 1, 2, 3, 4, 5);
}

__attribute__((noinline)) int wrap6(int a, int b, int c, int d, int e, int f)
{
    return add6(a, b, c, d, e, f + 1) + 1;
}

/* The fourth register argument is the caller's own, unchanged. */
__attribute__((noinline)) int keep_d(int a, int b, int c, int d)
{
    return pick5(a + 1, b, c, d, 9) + 1;
}

int (*volatile op)(int, int, int, int, int);

__attribute__((noinline)) int through(int x)
{
    return op(x, 1, 2, 3, 4) + 1;
}

int start(void)
{
    op = pick5;
    return call6(1) + wrap6(1, 2, 3, 4, 5, 6) + keep_d(1, 2, 3, 4) + through(3);
}
