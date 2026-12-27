// A slot above the home space that the callee only hands on: an argument, or
// a local variable of the caller that lies there. Each function's source says
// which. Compiled with a PDB, by MSVC only.
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
extern "C" int _fltused = 0;

struct Item {
    char *name;
    long long size, room;
    int a, b, c, d;
};
extern "C" {
__declspec(dllexport) int count;
__declspec(dllexport) void (*one)(void *);
__declspec(dllexport) void (*three)(void *, long long, int);
__declspec(dllexport) void (*narrow)(void *, long long, int, int, int);
__declspec(dllexport) void (*narrow_two)(void *, long long, int, int, int, int);
__declspec(dllexport) void (*wide)(void *, long long, int, int, long long);
__declspec(dllexport) void (*six)(void *, long long, int, int, long long, long long);
}
EXPORT NOINLINE void hand_one(void *p) { one(p); }
EXPORT NOINLINE void hand_three(void *p, long long n, int k) { three(p, n, k); }
EXPORT NOINLINE void hand_narrow(void *p, long long a, int b, int c, int d)
{
    narrow(p, a, b, c, d);
}
EXPORT NOINLINE void hand_two(void *p, long long a, int b, int c, int d, int e)
{
    narrow_two(p, a, b, c, d, e);
}
EXPORT NOINLINE void hand_wide(void *p, long long a, int b, int c, long long d)
{
    wide(p, a, b, c, d);
}

// The registers hold what the function received; the fifth is stored here.
EXPORT int narrow_fifth(Item *t, long long a, int b, int c)
{
    hand_narrow(t->name, a, b, c, 7);
    return count;
}
EXPORT int narrow_received(Item *t, long long a, int b, int c, int d)
{
    hand_narrow(t->name, a, b, c, d);
    return count;
}
EXPORT int narrow_sixth(Item *t, long long a, int b, int c)
{
    hand_two(t->name, a, b, c, 7, 8);
    return count;
}
EXPORT int wide_fifth(Item *t, long long a, int b, int c)
{
    hand_wide(t->name, a, b, c, 7);
    return count;
}
EXPORT int wide_received(Item *t, long long a, int b, int c, long long d)
{
    hand_wide(t->name, a, b, c, d);
    return count;
}
EXPORT int wide_repeated(Item *t, long long a, int b, int c)
{
    if (!a)
        return 0;
    hand_wide(t->name, a, b, c, a);
    return count;
}
EXPORT int wide_joined(Item *t, long long a, int b, int c)
{
    if (b)
        hand_wide(t->name, a, b, c, 1);
    else
        hand_wide(t->name, a, b, c, 2);
    return count;
}

// The slot is the first element of a local array.
EXPORT int local_first(Item *t)
{
    volatile long long seen[5];
    seen[0] = 0;
    hand_one(t);
    return count;
}
EXPORT int local_loaded(Item *t)
{
    volatile long long seen[5];
    seen[0] = 0;
    hand_one(t->name);
    return count;
}
EXPORT int local_after_work(Item *t, int k, int m, int w)
{
    volatile long long seen[5];
    seen[0] = 0;
    count = w;
    hand_one(t->name);
    return count;
}
EXPORT int local_made_third(Item *t)
{
    volatile long long seen[5];
    seen[0] = 0;
    hand_three(t->name, t->size, 0);
    return count;
}
EXPORT int local_handed_three(Item *t, long long n, int k)
{
    volatile long long seen[5];
    seen[0] = 0;
    hand_three(t, n, k);
    return count;
}
EXPORT int local_narrow(Item *t, int i)
{
    volatile int seen[10];
    seen[0] = 0;
    if (t[i].room > 15)
        hand_one(t[i].name);
    return i;
}
EXPORT int local_wide(Item *t, int i)
{
    volatile long long seen[5];
    seen[0] = 0;
    if (t[i].room > 15)
        hand_one(t[i].name);
    return i;
}

// Reads its fifth argument and hands all six on.
EXPORT NOINLINE void hand_read(void *p, long long a, int b, int c, long long d, long long e)
{
    if (d)
        six(p, a, b, c, d, e);
}
// More calls than are followed back from the last one.
EXPORT void many_read(Item *t)
{
#define PAIR(n) hand_read(t->name, 1, 2, 3, 40 + n, 60 + n);
    PAIR(0) PAIR(1) PAIR(2) PAIR(3) PAIR(4) PAIR(5) PAIR(6) PAIR(7) PAIR(8) PAIR(9)
    PAIR(10) PAIR(11) PAIR(12) PAIR(13) PAIR(14) PAIR(15) PAIR(16) PAIR(17) PAIR(18)
    count++;
}
