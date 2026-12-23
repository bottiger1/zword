// What registers merely happen to hold where the program goes on: table
// addresses of a `switch`, results nobody asked for, arguments of the call
// before. Beside each pattern a near miss where the value is real.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define OWN extern "C" __declspec(dllexport) __declspec(noinline)
#define IMPORT extern "C" __declspec(dllimport)
#else
#define API extern "C"
#define OWN extern "C" __attribute__((noinline, visibility("hidden")))
#define IMPORT extern "C"
#endif

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;

struct Object {
    virtual int first(int x);
    virtual u8 alive();
    virtual void moved(u32 *where);
    int kind;
    u32 place[4];
};

IMPORT u64 strlen(const char *text);
#ifdef _MSC_VER
#pragma intrinsic(strlen)
#endif
IMPORT void use(int x);
IMPORT Object *object_at(int index);

// --- a `switch` whose lowest case is not 0 ---------------------------------

API int low_case(int x)
{
    switch (x) {
    case 10: use(1); return 4;
    case 11: use(7); return 9;
    case 13: use(3); return 2;
    case 14: use(8); return 6;
    case 15: use(5); return 1;
    case 17: use(6); return 8;
    default: use(0); return 0;
    }
}

API int around_zero(int x)
{
    switch (x) {
    case -3: use(1); return 4;
    case -2: use(7); return 9;
    case -1: use(3); return 2;
    case 0: use(8); return 6;
    case 1: use(5); return 1;
    case 3: use(6); return 8;
    }
    return 77;
}

// The difference is a value of the function's own: it is stored too.
API int row_used(u32 x, u32 *out)
{
    u32 row = x - 10;
    *out = row;
    switch (row) {
    case 0: use(1); return 4;
    case 1: use(7); return 9;
    case 3: use(3); return 2;
    case 4: use(8); return 6;
    case 5: use(5); return 1;
    case 7: use(6); return 8;
    }
    return 77;
}

// --- registers a call finds as other work left them ------------------------

struct Record {
    int level;
    const char *file;
    u32 line;
    char *end;
};

OWN Record *start(Record *r, int level, const char *file, u32 line)
{
    r->level = level;
    r->file = file;
    r->line = line;
    r->end = 0;
    return r;
}

OWN void append(char **to, const char *text, u64 length)
{
    for (u64 i = 0; i < length; i++)
        *(*to)++ = text[i];
}

// Writes its third argument register before it reads it: MSVC counts the
// length up from -1 (`or r8, -1`).
OWN Record *add(Record *r, const char *text)
{
    append(&r->end, text, strlen(text));
    return r;
}

API void logs(Record *r)
{
    add(start(r, 3, "left.cpp", 0x5032), "CHECK failed: ");
}

// `or r8d, 0xff` reads R8: the third argument is one.
OWN u32 filled(u32 *to, u32 value, u32 bits)
{
    *to = value;
    return bits | 0xff;
}

OWN void keep(u32 *to, u32 value, u32 bits)
{
    to[1] = value;
    to[2] = bits;
}

// `bits` may stay in its register over the first call: the second takes it.
API u32 both_take(u32 *to, u32 value, u32 bits)
{
    keep(to, value, bits);
    return filled(to, value, bits);
}

struct Heap {
    virtual void drop(void *p);
};

IMPORT Heap *heap;

// Jumps through a pointer: whether anything takes the registers after the
// first is not known.
OWN void release(void *p)
{
    heap->drop(p);
}

struct Row {
    u16 *cells;
    u32 used;
    u16 first;
    u16 last;
};

// The loop computes in the argument registers; the way around it does not.
API void clear(Row *r)
{
    if (r->first != 0xffff) {
        for (u32 i = 0; i < r->used; i++) {
            u16 *cell = r->cells + i * 6;
            if (cell[0] != i) {
                cell[1] = r->last;
                cell[0] = (u16)i;
                r->last = (u16)i;
            }
        }
        r->first = 0xffff;
    }
    if (r->cells) {
        release(r->cells);
        r->cells = 0;
    }
}

IMPORT int *state();

OWN int draw()
{
    int *s = state();
    return *s = *s * 1103515245 + 12345;
}

// What the caller computed before a call without parameters is no argument.
API int drawn(float *out, int count)
{
    out[1] = out[0] * 2.0f;
    out[2] = (float)(count * 3);
    return draw() % 100;
}

// These are: the caller takes `draw` for a function of two.
API int drawn_with(float *out)
{
    out[1] = out[0] * 2.0f;
    return ((int (*)(int, int))draw)(5, 7) % 100;
}

// --- results of a function without one -------------------------------------

API void refresh()
{
    for (int i = 1; i <= 0x65; i++) {
        Object *o = object_at(i);
        if (!o)
            continue;
        if (o->alive() && o->place[2] != 0) {
            o->moved(&o->place[2]);
            o->place[2] = 0;
        }
    }
}

// The same walk with a result.
API Object *last_alive()
{
    Object *found = 0;
    for (int i = 1; i <= 0x65; i++) {
        Object *o = object_at(i);
        if (!o)
            continue;
        if (o->alive()) {
            o->moved(&o->place[2]);
            found = o;
        }
    }
    return found;
}

// --- a truth value in the low byte -----------------------------------------

struct Shape {
    u8 kind;
    u8 solid;
    u16 flags;
    int marks;
    Shape *next;
};

static inline bool needs(const Shape *s, u16 flags)
{
    switch (s->kind) {
    case 0:
    case 1:
    case 6:
        return !(flags & 0x40) && (s->solid & 0xfd) != 0;
    case 2:
        return s->marks == 9;
    case 3:
    case 5:
        return false;
    case 4:
        return (flags & 3) != 0;
    default:
        return true;
    }
}

OWN void mark(Shape *s)
{
    s->marks++;
}

API void shaped(Shape *s, int change)
{
    if (change & 2) {
        if (needs(s, s->flags))
            mark(s);
        change |= 5;
    }
    s->flags = (u16)change;
}

// The bits above the byte are the result's.
API u64 low_set(u64 x, u8 y)
{
    return (x & 0xffffffffffffff00ull) | (u8)(y + 1);
}

// --- a function that calls itself ------------------------------------------

API void walk(Shape *s, int change)
{
    while (s) {
        if (s->next && (change & 4))
            walk(s->next, change & 3);
        s->marks += change;
        s = s->next;
    }
}
