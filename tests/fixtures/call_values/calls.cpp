// cl /nologo /O2 /GS- /Zi /LD calls.cpp /link /NOENTRY /OPT:REF /INCREMENTAL:NO
// g++ -O2 -shared -fPIC -nostdlib -o calls.so calls.cpp
#ifdef _MSC_VER
#define OUT extern "C" __declspec(dllexport, noinline)
#else
#define OUT extern "C" __attribute__((noinline, noclone, noipa))
#endif

struct store {
    int items;
    unsigned limit;
    long long total;
    unsigned char state;
};

volatile int turns;

// Each changes the store it is given.
OUT int count(store *s, int more) { turns++; s->items += more; return s->items - 3; }
OUT unsigned char state(store *s) { turns++; s->state ^= 1; return s->state; }
OUT store *next(store *s) { turns++; s->items++; return s->items > 9 ? s + 1 : s; }
OUT void note(store *s, unsigned n) { turns++; s->total += n; }

// -1 is above 9 as an unsigned number.
OUT void many(store *s) {
    if ((unsigned)count(s, 2) > 9)
        s->limit = 1;
}

// `s->items` is read after the call, which changes it.
OUT void beside(store *s) {
    if (count(s, 2) != s->items)
        s->limit = 2;
}

OUT void members(store *s) { s->total = next(s)->limit; }

OUT void handed(store *s) { note(s, (unsigned)count(s, 5)); }

OUT int narrow(store *s) {
    if ((unsigned char)count(s, 7) == 0)
        return 4;
    return s->items;
}

OUT int either(store *s, int all) {
    if (all && state(s) == 2)
        return 1;
    return s->items;
}

// `turns` is read after the call, which changes it.
OUT int reread(store *s) {
    unsigned char now = state(s);
    if (now == turns)
        s->items = 1;
    return 5;
}

// The call runs whatever `all` is.
OUT int always(store *s, int all) {
    unsigned char now = state(s);
    if (all && now == 2)
        return 1;
    return s->items;
}

// A call that changes what its reader calls or reads beside it.
typedef int (*opened)(int);
struct source { static opened reader; };
static opened on_open;
opened source::reader;
static int v8;
OUT int install(opened f) { on_open = source::reader = f; return 3 + ++v8; }

// A member in a register: the text has a name of its own for it, `v1`.
struct result { int fd; };

// The pointer is read after `install`, which sets it.
OUT int start(opened f) { result r; r.fd = install(f); return on_open(r.fd); }
OUT int start_member(opened f) { result r; r.fd = install(f); return source::reader(r.fd) + 1; }

// So is `v8`, which is no variable of this function.
OUT int beside_global(opened f) { result r; r.fd = install(f); return r.fd * v8; }
OUT void handed_global(store *s, opened f) { result r; r.fd = install(f); note(s, r.fd ^ v8); }
