/* Frame objects: stack parameters, buffers and arrays passed by address,
 * a structure filled by a callee, a variadic function, an alloca user and
 * a realigned frame. Built by build.sh; every function is kept apart
 * (noinline) so each call stays a call. */

typedef __builtin_va_list va_list;

volatile int sink;

#ifdef _WIN32
/* The stack probe MinGW code calls before a large or variable allocation;
 * without the runtime it touches nothing. */
__asm__(".globl ___chkstk_ms\n___chkstk_ms:\n    ret\n");
#endif

__attribute__((noinline)) void fill(void *p, int n)
{
    char *c = p;
    for (int i = 0; i < n; i++)
        c[i] = (char)(i + sink);
}

__attribute__((noinline)) int use(const void *p, int n)
{
    const unsigned char *c = p;
    int s = 0;
    for (int i = 0; i < n; i++)
        s += c[i];
    return s;
}

/* Reads stack parameters (the seventh and eighth on System V, the fifth
 * to eighth on Microsoft x64) at 32 bits. */
__attribute__((noinline)) int eight(int a, int b, int c, int d, int e, int f,
                                    int g, int h)
{
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8;
}

/* A byte buffer whose extent only the callees know. */
__attribute__((noinline)) int buffer(int n)
{
    char name[24];
    fill(name, n);
    return use(name, n);
}

/* An array indexed by a variable next to a scalar passed by address. */
__attribute__((noinline)) int indexed(int n)
{
    int a[8];
    int t;
    fill(a, sizeof a);
    fill(&t, sizeof t);
    return a[n & 7] + t;
}

struct dog {
    int legs;
    int age;
    long long weight;
};

__attribute__((noinline)) void init_dog(struct dog *d)
{
    d->legs = 4 + sink;
    d->age = 3 + sink;
    d->weight = 20 + sink;
}

/* A structure filled by a callee and read member by member. */
__attribute__((noinline)) int dog(void)
{
    struct dog d;
    init_dog(&d);
    return d.legs + d.age + (int)d.weight;
}

__attribute__((noinline)) int vsum(int n, ...)
{
    va_list ap;
    __builtin_va_start(ap, n);
    int s = 0;
    for (int i = 0; i < n; i++)
        s += __builtin_va_arg(ap, int);
    __builtin_va_end(ap);
    return s;
}

__attribute__((noinline)) int dynamic(int n)
{
    char *p = __builtin_alloca(n);
    fill(p, n);
    return use(p, n);
}

__attribute__((noinline)) int aligned(int n)
{
    _Alignas(64) char b[64];
    fill(b, n);
    return use(b, n);
}

int entry(void)
{
    int x = sink;
    return eight(x, 1, 2, 3, 4, 5, 6, 7) + buffer(x) + indexed(x) + dog() +
           vsum(3, x, 2, 1) + dynamic(x) + aligned(x);
}
