// Copies of `float` and `double` members of globals and of objects on the
// stack, which both compilers make with integer registers, and copies of the
// same width between members of other types.
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline))
#endif

struct Vec { float x, y, z; };
union Word { float number; int whole; };
struct Body {
    int id;
    Vec place;
    Vec turn;
    float size;
    double mass;
    Word word;
    int count;
};
struct Event {
    int kind;
    Vec from;
    double weight;
    Word word;
    int count;
};

extern "C" int _fltused;
int _fltused;

Body g_body;
Vec g_zero;
volatile int g_calls;

NI void use(Vec &v) { g_calls = g_calls + (int)(v.x + v.y * v.z); v.x = 0; }
NI void send(Event &e) {
    g_calls = g_calls + e.kind + e.word.whole + e.count + (int)(e.from.x + e.from.y * e.from.z + e.weight);
    e.kind = 0;
}
NI void keep(volatile Vec &v) { g_calls = g_calls + (int)(v.x + v.y * v.z); }
NI void step() { g_calls = g_calls + 1; }

// Between a global and what a parameter refers to, both ways.
EX void to_global(const Vec &from, const Vec &turn) {
    g_body.place = from;
    g_body.turn = turn;
}
EX void from_global(Body *body) {
    body->place = g_zero;
    body->mass = g_body.mass;
}

// Into and out of objects on the stack.
EX void to_stack(const Body *body) {
    Event event;
    event.kind = 7;
    event.from = body->place;
    event.weight = body->mass;
    event.word.whole = 3;
    event.count = 4;
    send(event);
}
EX void from_stack(Body *body) {
    Vec v = body->turn;
    use(v);
    body->place = v;
}
EX void on_the_stack(const Body *body) {
    Vec one = body->place;
    use(one);
    Vec two = one;
    use(two);
    use(one);
}

// In a register of its own over a call.
EX void over_a_call(Body *body) {
    float size = g_body.turn.z;
    step();
    body->size = size;
}

// The bits of an `int` in a `float`, and of a `float` in an `int`.
EX void bits_in(Body *body) { *(int *)&g_body.size = body->count; }
EX void bits_out(Body *body) { body->count = *(int *)&g_body.size; }
EX void bits_on_the_stack(const Body *body) {
    Vec v;
    v.x = 1.0f;
    *(int *)&v.y = body->count;
    v.z = 2.0f;
    use(v);
}

// A member of a union, and an object that is `volatile`.
EX void of_a_union(const Body *body) {
    Event event;
    event.kind = 1;
    event.from.x = event.from.y = event.from.z = 0;
    event.weight = 0;
    event.word = body->word;
    event.count = 0;
    send(event);
}
EX void kept_volatile(const Body *body) {
    volatile Vec v;
    v.x = 0;
    v.y = 0;
    v.z = body->place.z;
    keep(v);
}
