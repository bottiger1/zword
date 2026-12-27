// What each call passes stands in the source; the text of the caller has to
// show it or say at the call that it does not. Nothing is known of what a
// call through a pointer or a virtual table takes.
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

struct Source {
    int kind, count;
    float low;
};
struct Sink {
    virtual void begin();
    virtual void put(void *to, float amount, void *from);
    virtual void wide(void *to, double amount, void *from);
    virtual float lead(float amount, void *from);
    virtual void eight(void *a, int b, int *c, int *d, int *e, long long f, float g);
};
struct Pair {
    float x, y;
};
extern "C" {
SHARED float (*rate)(Source *);
SHARED double (*wide_rate)(Source *);
SHARED void (*put)(void *, float, void *);
SHARED void (*put_wide)(void *, double, void *);
SHARED void (*put_last)(void *, void *, float);
SHARED void (*five)(int, int, int, int, int, int);
SHARED int (*plain)(int *, int);
SHARED float total;
SHARED int size;
SHARED long long sum;
SHARED void (*three)(int *, int, int *);
SHARED void (*wide_six)(int, int, int, int, long long, long long);
SHARED void (*numbered)(int, int, int, double, int);
}

// The value is 1.0f or what the call returned.
EXPORT void merged_virtual(Sink *sink, Source *s, void *to, void *from)
{
    float amount = 1.0f;
    if (s->kind)
        amount = rate(s);
    sink->put(to, amount, from);
    size++;
}
EXPORT void merged_pointer(Source *s, void *to, void *from)
{
    float amount = 1.0f;
    if (s->kind)
        amount = rate(s);
    put(to, amount, from);
    size++;
}
// The same as the last thing the function does.
EXPORT void merged_tail(Source *s, void *to, void *from)
{
    float amount = 1.0f;
    if (s->kind)
        amount = rate(s);
    put(to, amount, from);
}
// Zero in either width comes from the same instruction.
EXPORT void merged_zero_wide(Source *s, void *to, void *from)
{
    double amount = 0.0;
    if (s->kind)
        amount = wide_rate(s);
    put_wide(to, amount, from);
    size++;
}
EXPORT void merged_wide(Source *s, void *to, void *from)
{
    double amount = 2.5;
    if (s->kind)
        amount = wide_rate(s);
    put_wide(to, amount, from);
    size++;
}
EXPORT void merged_loaded(Source *s, void *to, void *from)
{
    float amount = s->low;
    if (s->kind)
        amount = rate(s);
    put(to, amount, from);
    size++;
}
// Two calls and no number of known width.
EXPORT void merged_two(Source *s, void *to, void *from)
{
    float amount;
    if (s->kind)
        amount = rate(s);
    else
        amount = rate(s + 1);
    put(to, amount, from);
    size++;
}
EXPORT void merged_loop(Source *s, void *to, void *from)
{
    float amount = 1.0f;
    for (int i = 0; i < s->count; i++) {
        put(to, amount, from);
        amount = rate(s + i);
    }
}
EXPORT void merged_first(Sink *sink, Source *s, void *from)
{
    float amount = 1.0f;
    if (s->kind)
        amount = rate(s);
    sink->lead(amount, from);
    size++;
}
// The number is no argument: the call after it takes an address and a count.
EXPORT void not_passed(Source *s, int *to)
{
    float amount = 1.0f;
    if (s->kind)
        amount = rate(s);
    total = amount * 3.0f;
    plain(to, 4);
    size++;
}

NOINLINE static void take(void *to, float amount, void *from)
{
    *(float *)to = amount * *(float *)from;
    size++;
}
EXPORT void merged_known(Source *s, void *to, void *from)
{
    float amount = 1.0f;
    if (s->kind)
        amount = rate(s);
    take(to, amount, from);
    size++;
}
// The callee reads no number.
NOINLINE static void count_up(int *to, int by)
{
    *to += by;
    size++;
}
EXPORT void known_takes_none(Source *s, int *to)
{
    float amount = 1.0f;
    if (s->kind)
        amount = rate(s);
    total = amount * 3.0f;
    count_up(to, 4);
    size++;
}

// Hands its own arguments on, stack slots included.
EXPORT NOINLINE void forward(int a, int b, int c, int d, int e, int f)
{
    five(a, b, c, d, e, f);
}
// Many calls before the last one, each of which stores all its slots.
EXPORT void many_forwards(int *v)
{
    forward(v[0], 1, 2, 3, 40, 50);
    forward(v[1], 1, 2, 3, 41, 51);
    forward(v[2], 1, 2, 3, 42, 52);
    forward(v[3], 1, 2, 3, 43, 53);
    forward(v[4], 1, 2, 3, 44, 54);
    forward(v[5], 1, 2, 3, 45, 55);
    forward(v[6], 1, 2, 3, 46, 56);
    forward(v[7], 1, 2, 3, 47, 57);
    forward(v[8], 1, 2, 3, 48, 58);
    forward(v[9], 1, 2, 3, 49, 59);
    forward(v[10], 1, 2, 3, 60, 70);
    forward(v[11], 1, 2, 3, 61, 71);
    forward(v[12], 1, 2, 3, 62, 72);
    forward(v[13], 1, 2, 3, 63, 73);
    forward(v[14], 1, 2, 3, 64, 74);
    forward(v[15], 1, 2, 3, 65, 75);
    forward(v[16], 1, 2, 3, 66, 76);
    forward(v[17], 1, 2, 3, 67, 77);
    forward(v[18], 1, 2, 3, 68, 78);
    size++;
}

// Hands on what it was given; its own code reads none of it.
EXPORT NOINLINE void hand_on(int *a, int b)
{
    plain(a, b);
}

// Two arguments, and registers left over from work before them.
EXPORT void spare_after(Source *s, int *to)
{
    int part = s->count * 3;
    size = part + s->kind;
    sum = (long long)(part ^ s->kind) * s->count;
    hand_on(to, 4);
    size++;
}

EXPORT NOINLINE void hand_on_three(int *a, int b, int *c)
{
    three(a, b, c);
}

// Three arguments, the last made for the call alone.
EXPORT void three_made(Source *s, int *to)
{
    size = s->kind;
    hand_on_three(to, 4, to + s->count);
    size++;
}

// The same with arguments that fill their slots, nineteen times.
EXPORT NOINLINE void forward_wide(int a, int b, int c, int d, long long e, long long f)
{
    wide_six(a, b, c, d, e, f);
}
EXPORT void many_wide(int *p)
{
#define PAIR(n) forward_wide(*p, 1, 2, 3, 40 + n, 60 + n);
    PAIR(0) PAIR(1) PAIR(2) PAIR(3) PAIR(4) PAIR(5) PAIR(6) PAIR(7) PAIR(8) PAIR(9)
    PAIR(10) PAIR(11) PAIR(12) PAIR(13) PAIR(14) PAIR(15) PAIR(16) PAIR(17) PAIR(18)
}

// Two arguments, and a local variable at the bottom of the frame, where a
// fifth one would lie.
EXPORT int narrow_local(Source *s, int *to)
{
    volatile int seen[5];
    seen[0] = 0;
    size = s->kind;
    hand_on(to, s->count);
    return size;
}
EXPORT int wide_local(Source *s, int *to)
{
    volatile long long seen[5];
    seen[0] = 0;
    size = s->kind;
    hand_on(to, s->count);
    return size;
}

static NOINLINE void tick()
{
    size++;
}
static NOINLINE void weigh(int *a, int b, int *c)
{
    sum = *a * b + *c;
}

// Three arguments, which a compiler that sees tick() may set before it.
EXPORT void made_before_tick(Source *s, int *to)
{
    size = s->kind;
    tick();
    hand_on_three(to, 4, (int *)16);
    size++;
}

// Two arguments; the third register still holds what weigh() was given.
EXPORT void left_by_weigh(int *to)
{
    weigh(to, 5, to + 3);
    hand_on(to, 4);
    size++;
}
