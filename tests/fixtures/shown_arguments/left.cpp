// A number the function stores and passes as well: the register it is passed
// in holds it in any case, so that the code does not say that it is passed.
// Nothing is known of what a call through a pointer takes.
#if defined(_MSC_VER)
#define EXPORT extern "C" __declspec(dllexport)
#define SHARED __declspec(dllexport)
#define NOINLINE __declspec(noinline)
extern "C" {
int _fltused = 0;
}
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define SHARED __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif

struct Block {
    long long a, b;
};
extern "C" {
SHARED float total;
SHARED double wide_total;
SHARED int size;
SHARED Block first, second;
SHARED void (*one)(int *);
SHARED void (*passed)(int *, float);
SHARED void (*passed_wide)(int *, double);
SHARED double (*made)(int *);
SHARED long long (*eight)(long long, long long, long long, long long, long long, long long,
                          long long, long long);
}

// Stored and passed.
EXPORT void stored_and_passed(int **p, float t)
{
    total = t * 2;
    passed(*p, total);
    size++;
}
// Stored alone: the same code but for the pointer.
EXPORT void stored_alone(int **p, float t)
{
    total = t * 2;
    one(*p);
    size++;
}
// Passed as loaded, and read for what is stored.
EXPORT void read_and_passed(int **p, float *t)
{
    float v = *t;
    total = v + v;
    passed(*p, v);
    size++;
}
EXPORT void read_alone(int **p, float *t)
{
    float v = *t;
    total = v + v;
    one(*p);
    size++;
}
// The last thing the function does.
EXPORT void stored_and_passed_last(int **p, int n)
{
    wide_total = n;
    passed_wide(*p, wide_total);
}

// None of these leaves a number in the register.
EXPORT void zero_stored(int **p)
{
    total = 0;
    one(*p);
    size++;
}
EXPORT void block_copied(int **p)
{
    first = second;
    one(*p);
    size++;
}
// The list shows it.
EXPORT void passed_alone(int **p, int n)
{
    passed_wide(*p, n * 3.0);
    size++;
}
// What the callee takes is known: it is in the image.
NOINLINE void counted(int *p)
{
    size += *p;
}
EXPORT void stored_before_a_known_one(int **p, float t)
{
    total = t * 2;
    counted(*p);
    size++;
}

// The arguments past the registers lie in the frame, which an index reaches.
EXPORT long long beside_an_array(long long *p, unsigned long long n)
{
    long long kept[7];
    for (int i = 0; i < 7; i++)
        kept[i] = p[i] ^ size;
    long long v = kept[n % 7] + 3;
    return eight(v, n, n, n, n, n, v, n) + kept[(n + 1) % 7];
}
// The same through a function that only jumps on.
NOINLINE long long on_to_eight(long long a, long long b, long long c, long long d, long long e,
                               long long f, long long g, long long h)
{
    return eight(a, b, c, d, e, f, g, h);
}
EXPORT long long beside_an_array_and_on(long long *p, unsigned long long n)
{
    long long kept[7];
    for (int i = 0; i < 7; i++)
        kept[i] = p[i] ^ size;
    long long v = kept[n % 7] + 3;
    return on_to_eight(v, n, n, n, n, n, v, n) + kept[(n + 1) % 7];
}
