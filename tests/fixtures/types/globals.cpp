// Globals, static locals and function addresses the debug information
// names. Built with MSVC (pdb/globals_*.dll) and GCC (dwarf/globals_*.so);
// see the README of each directory.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define APART __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((noipa, visibility("default")))
#define APART __attribute__((noipa))
#endif

typedef unsigned long long u64;

struct Point {
    int x;
    int y;
    const char *label;
};
struct Line {
    Point ends[2];
    short width;
    short style;
};
struct Node {
    Node *next;
    int value;
};
enum Mode { MODE_IDLE = 0, MODE_RUN = 3, MODE_STOP = 9 };
struct Flags {
    unsigned low : 3;
    unsigned kind : 9;
    unsigned high : 20;
};
union Value {
    float real;
    unsigned bits;
};

Point origin;
Line lines[8];
Node *head;
Mode mode;
Flags flags;
Value value;
float ratio;
namespace store {
Line current;
}

typedef int (*Handler)(int);
Handler handler;
Point *cursor;
int *slot;

API void place(int x, const char *label) {
    origin.y = x;
    origin.label = label;
}
API int line_width(int i) { return lines[i & 7].width; }
API void second_line(short style) { lines[2].ends[1].y = style; lines[2].style = style; }
API void scoped(int x) { store::current.ends[1].x = x; }
API int first_value(void) { return head ? head->value : 0; }
API void push(Node *node) { node->next = head; head = node; }
API int running(void) { return mode == MODE_RUN; }
API void stop(void) { mode = MODE_STOP; }
API unsigned flag_kind(void) { return flags.kind; }
API unsigned value_bits(void) { return value.bits; }
API float value_real(float by) { return value.real * by + ratio; }
// The access is x and y at once: it fits no member.
API void move_both(u64 both) { *(u64 *)&origin = both; }
// The address of a global, of an element and of a member of one.
API void point_at(int which) {
    cursor = which ? &lines[3].ends[1] : &origin;
    slot = &store::current.ends[0].y;
}

// Static locals of one name in two functions.
API int next_even(void) {
    static int count = 2;
    count += 2;
    return count;
}
API int next_odd(void) {
    static int count = 1;
    count += 2;
    return count;
}
// Both in one function, by inlining.
static inline int tick_a(void) { static int ticks; return ++ticks; }
static inline int tick_b(void) { static int ticks; return ticks += 5; }
API int both(void) { return tick_a() * tick_b(); }
// A static local with the name of a parameter elsewhere.
API int shadow(int origin_y) {
    static Point last;
    last.x = origin_y;
    return last.y + origin.y;
}

APART int twice(int v) { return v * 2 + 1; }
APART int fold_one(int v) { return v ^ 0x55; }
APART int fold_two(int v) { return v ^ 0x55; }
API void install(int which) { handler = which ? twice : fold_one; }
API void install_two(void) { handler = fold_two; }

// Defined in globals_bare.cpp, which has no debug information.
template <int N> int scaled(int v);
int bare_total(int v);
API int use_bare(int v) { return scaled<7>(v) + bare_total(v); }
API void install_bare(void) { handler = scaled<7>; }

#ifdef _MSC_VER
extern "C" int entry(void *, unsigned, void *) { return 1; }
#endif
