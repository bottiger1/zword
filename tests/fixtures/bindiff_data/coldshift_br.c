/* Linked into the coldshift builds, compiled at -O1: only a conditional
 * branch's target changes with the edit (goto out to goto mid), so what
 * differs is a branch distance, which no shift row describes. */
extern int exti(int);

__attribute__((noinline)) int br2(int a, int b) {
    int r = 0;
    if (a > 5) {
        r = exti(a);
        if (b > 2) goto out;
        r += exti(b);
#ifdef EDIT_field
        if (b < -7) goto mid;
#else
        if (b < -7) goto out;
#endif
    }
    r += exti(a + b);
mid:
    r += exti(r);
out:
    return r;
}
