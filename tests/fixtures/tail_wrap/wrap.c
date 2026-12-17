/* A wrapper whose last act is a tail jump to a function defined apart
 * from it. The callee is reached only by that jump, yet it is a function
 * of its own: a change to it is its change, not the wrapper's. And two
 * functions whose rare path gcc moves to a part of its own: tw_check,
 * with no frame (tw_check.cold), and tw_scan, which pushes registers
 * around its calls to the exported tw_peek (tw_scan.cold). EDIT changes
 * only the callee and the rare paths. Built by build.sh; see README.md. */
#ifdef _MSC_VER
#define X __declspec(dllexport)
#define N __declspec(noinline)
#define COLD
#define RARE(c) (c)
#else
#define X __attribute__((visibility("default")))
#define N __attribute__((noinline))
#define COLD __attribute__((cold))
#define RARE(c) __builtin_expect((c), 0)
#endif
#ifdef EDIT
#define K 5
#define C 9
#else
#define K 3
#define C 7
#endif
volatile int tw_sink;

static N int tw_step(int x)
{
    return x ^ tw_sink;
}

/* It calls, so it keeps registers across the loop: cl gives it an
 * exception directory row of its own. */
static N int tw_mix(const int *v, int n)
{
    int s = 0;
    for (int i = 0; i < n; i++)
        s += tw_step(v[i]) * K + (s >> 2);
    tw_sink = s;
    return s;
}

X int tw_wrap(const int *v, int n)
{
    if (!v)
        return -1;
    tw_sink = n;
    return tw_mix(v, n + 1);
}

static N COLD void tw_fail(int x)
{
    tw_sink = x;
}

X int tw_check(int x)
{
    if (RARE(x < 0)) {
        tw_fail(x * C);
        return -C;
    }
    return x + 1;
}

/* Exported, so a caller assumes every call-clobbered register lost. */
X N int tw_peek(int x)
{
    return x + tw_sink;
}

/* It keeps registers across its calls: gcc's tw_scan.cold starts in the
 * frame tw_scan set up, and its unwind entry says so. */
X int tw_scan(const int *v, int n)
{
    int s = 0;
    for (int i = 0; i < n; i++) {
        s += tw_peek(v[i]);
        if (RARE(s < 0)) {
            tw_fail(s * C);
            s = -s;
        }
    }
    return s;
}
