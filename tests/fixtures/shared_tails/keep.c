/* A tail whose shortened layout prints no shorter than the copies: the
 * copies stay. Built by build.sh; see README.md. */
#ifdef _MSC_VER
#define X __declspec(dllexport)
#define N __declspec(noinline)
#else
#define X __attribute__((visibility("default")))
#define N __attribute__((noinline))
#endif
volatile int sink;
N void release(unsigned *p, unsigned n) { sink = (int)(p[0] + n); }

/* A cleanup label reached from inside loops by break-like gotos and by
 * continue paths: the label kept once costs a goto and saves no line. */
X int kp_loopgoto(unsigned *p, unsigned n, unsigned m)
{
    int rc = 0;
    for (unsigned i = 0; i < (n & 15); i++) {
        if (p[i & 31] == m) { rc = (int)i; goto done; }
        if (p[(i + 1) & 31] & 1) continue;
        for (unsigned j = 0; j < (m & 7); j++) {
            if (p[j] == i) goto fail;
            if (j == i) break;
            p[50 + j] += i;
        }
    }
    rc = -2;
    goto done;
fail:
    release(p, n);
    release(p, m);
    rc = -1;
done:
    p[60] = (unsigned)rc;
    return rc;
}
