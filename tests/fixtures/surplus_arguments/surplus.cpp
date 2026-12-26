// Calls beside registers and stack slots that hold what the code before them
// needed. What each call passes is what its line says.
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define API extern "C" __declspec(dllexport)
typedef char *list;
extern "C" void __cdecl __va_start(list *, ...);
#define va_start(l, last) __va_start(&l, last)
#define va_int(l) (*(int *)((l += 8) - 8))
#else
#define NOINLINE __attribute__((noinline, noclone))
#define API extern "C" __attribute__((visibility("default")))
typedef __builtin_va_list list;
#define va_start(l, last) __builtin_va_start(l, last)
#define va_int(l) __builtin_va_arg(l, int)
#endif
typedef unsigned long long u64;
typedef unsigned short u16;

// A tree of nodes that name each other by index: `turn` takes two arguments,
// and the products that found a node are left in other registers.
struct Node {
    u16 left, right, up, red;
    unsigned key;
};
struct Tree {
    u64 pad;
    Node *nodes;
    u16 root;
    void turn_left(u16 at);
    void turn_right(u16 at);
};
NOINLINE void Tree::turn_left(u16 at) {
    u16 other = nodes[at].right;
    nodes[at].right = nodes[other].left;
    if (nodes[other].left != 0xffff)
        nodes[nodes[other].left].up = at;
    nodes[other].up = nodes[at].up;
    if (at == root)
        root = other;
    else if (nodes[nodes[at].up].left == at)
        nodes[nodes[at].up].left = other;
    else
        nodes[nodes[at].up].right = other;
    nodes[other].left = at;
    nodes[at].up = other;
}
NOINLINE void Tree::turn_right(u16 at) {
    u16 other = nodes[at].left;
    nodes[at].left = nodes[other].right;
    if (nodes[other].right != 0xffff)
        nodes[nodes[other].right].up = at;
    nodes[other].up = nodes[at].up;
    if (at == root)
        root = other;
    else if (nodes[nodes[at].up].right == at)
        nodes[nodes[at].up].right = other;
    else
        nodes[nodes[at].up].left = other;
    nodes[other].right = at;
    nodes[at].up = other;
}
API void balance(Tree *t, u16 at) {
    while (at != t->root && t->nodes[t->nodes[at].up].red) {
        u16 up = t->nodes[at].up, above = t->nodes[up].up;
        if (up == t->nodes[above].left) {
            u16 other = t->nodes[above].right;
            if (other != 0xffff && t->nodes[other].red) {
                t->nodes[up].red = t->nodes[other].red = 0;
                t->nodes[above].red = 1;
                at = above;
                continue;
            }
            if (at == t->nodes[up].right) {
                at = up;
                t->turn_left(at);
            }
            t->nodes[t->nodes[at].up].red = 0;
            t->nodes[t->nodes[t->nodes[at].up].up].red = 1;
            t->turn_right(t->nodes[t->nodes[at].up].up);
        } else {
            at = above;
        }
    }
    t->nodes[t->root].red = 0;
}

// The table of the object is loaded for the call.
struct Store {
    virtual void lock();
    virtual void unlock();
    virtual void drop(int *what);
    virtual int seen(const void *table);
    int *items[4];
    int count;
};
NOINLINE int *find(Store *s, int index) { return s->items[index & s->count]; }
API void release(Store *s, int index) {
    int *found = find(s, index);
    s->unlock();
    s->drop(found);
}
// Here it is copied to be passed.
API int shown(Store *s) { return s->seen(*(const void **)s) + 1; }

// The size of an array: the high half of the product says it is too large.
// Where it is passed itself, it is an argument.
struct Pool {
    virtual void *take(u64 bytes);
    virtual u64 both(u64 low, u64 high);
};
#ifdef _MSC_VER
extern "C" u64 _umul128(u64, u64, u64 *);
#define MUL(a, b, high) _umul128(a, b, &high)
#else
static inline u64 mul(u64 a, u64 b, u64 *high) {
    unsigned __int128 all = (unsigned __int128)a * b;
    *high = all >> 64;
    return all;
}
#define MUL(a, b, high) mul(a, b, &high)
#endif
API void *many(Pool *p, u64 count) {
    u64 high, low = MUL(count, 24, high);
    return (char *)p->take(high ? ~0ull : low) + 1;
}
API u64 product(Pool *p, u64 a, u64 b) {
    u64 high, low = MUL(a, b, high);
    return p->both(low, high) + 1;
}

// The callee saves every register. The format string has one conversion;
// where it has more, or a width of its own, there are more arguments.
NOINLINE int say(const char *format, ...) {
    list l;
    va_start(l, format);
    int sum = 0;
    for (; *format; ++format)
        if (*format == '%')
            sum += va_int(l);
    return sum;
}
int state;
NOINLINE int set(int *to, int value, int more) { *to = value; return state += more; }
NOINLINE void clear(int *what) { *what = 0; }
API int tell(int *to, int who) {
    set(to, who, 0x11);
    clear(to);
    return say("name %d\n", who) + 1;
}
API int tell_two(int *to, int who, int age) {
    int next = age * 3;
    *to = next;
    return say("%d is %d\n", who, next) + 1;
}
API int tell_wide(int *to, int who, int age) {
    int next = age * 3;
    *to = next;
    return say("%*d\n", who, next) + 1;
}
API int tell_part(int *to, int part) {
    set(to, part, 0x11);
    clear(to);
    return say("%d%% done\n", part) + 1;
}

// Straight code of more instructions than a block of the graph has.
int names;
NOINLINE void name(int *to, const char *what, int index, int a, int b, int c, const char *kind) {
    *to += what[index] + a + b + c + *kind;
}
#define ONE(i) name(&names, "first" #i, i, 1, 2, 3, "kind");
#define TEN(i) ONE(i##0) ONE(i##1) ONE(i##2) ONE(i##3) ONE(i##4) ONE(i##5) ONE(i##6) ONE(i##7)
API void straight() { TEN(1) TEN(2) TEN(3) TEN(4) TEN(5) TEN(6) TEN(7) TEN(10) }

// Globals only their addresses name.
const char *shown_names[2];
const char *other_names[2];
API void fill(const char *a) {
    shown_names[0] = "one";
    other_names[1] = "two";
    shown_names[1] = a;
}
