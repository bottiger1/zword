/* Tails a function reaches from more than one place: laid out once where
 * no goto is needed, kept where the code repeats them or where the rest
 * leaves. Built by build.sh; see README.md. */
#ifdef _MSC_VER
#define X __declspec(dllexport)
#define N __declspec(noinline)
#else
#define X __attribute__((visibility("default")))
#define N __attribute__((noinline))
#endif
volatile int sink;
N int ready(void) { return sink; }
N int busy(void) { return sink + 1; }
N void note(int v) { sink = v; }
N int finish(void *p) { sink = (int)(long long)p; return sink; }
N int finish2(void *p) { sink = (int)(long long)p + 1; return sink; }
N int other(void *p, int k) { sink = k; return (int)(long long)p; }

/* An early jump to the tail: gcc writes the tail again in the arm
 * (`if (busy) { T } R; T`), clang and cl once. */
X int tl_invert(void *p, int k)
{
    int v;
    if (!ready())
        return other(p, k);
    if (busy())
        goto done;
    note(1);
    if (sink)
        note(9);
    note(3);
done:
    v = finish(p);
    if (k == 0)
        return v;
    return finish2(p);
}

/* gcc ends the arm with a copy of the tail (`if (busy) { R; T } T`),
 * clang and cl jump to it. */
X int tl_arm(void *p, int k)
{
    int v;
    if (!ready())
        return other(p, k);
    if (!busy())
        goto done;
    note(1);
    note(2);
    note(3);
done:
    v = finish(p);
    if (k == 0)
        return v;
    return finish2(p);
}

/* The rest returns on a path of its own: the copy stays. */
X int tl_leaves(void *p, int k)
{
    int v;
    if (!ready())
        return other(p, k);
    if (busy())
        goto done;
    note(1);
    if (sink)
        return 5;
    note(3);
done:
    v = finish(p);
    if (k == 0)
        return v;
    return finish2(p);
}

/* The compiler repeats the tail itself: both stay. */
X int tl_repeated(void *p, int k)
{
    int r = busy();
    if (r & 4) {
        note(r);
        return finish2(p) + k;
    }
    note(1);
    note(2);
    return finish2(p) + k;
}
