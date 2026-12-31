// What the header of a function lists: the parameters its own symbol allows
// (System V), and none for the bits above a byte it writes (Microsoft x64).
// Built by build.sh.
typedef unsigned long long u64;

struct Sink {
    virtual void begin();
    virtual void take(int value);
    virtual bool more();
    virtual void flag(bool on);
    virtual void two(u64 value, bool on);
};

struct Big {
    u64 words[5];
};

struct Node {
    Sink *sink;
    Node *next;
    int count;
    float scale;

    void visit(int value);
    void scaled();
    void unscaled(float by);
    Big wide(int value);
    static void every(Node *first, int value);
};

struct Pair {
    u64 low, high;
};

#define KEEP extern "C" __attribute__((used))

#ifdef __GNUC__

// Two parameters, `this` and `value`. The remainder is computed in RAX, RCX and
// RDX on one path; on the other they hold what the caller left there. The
// method called may take none of them, one or more.
void Node::visit(int value) {
    if (value > 5)
        count = count % 7;
    sink->take(value);
}

// One parameter; XMM0 and XMM1 are left over on one path.
void Node::scaled() {
    if (count > 5)
        scale = scale * 3.0f + 1.0f;
    sink->begin();
}

// `this` and a number.
void Node::unscaled(float by) {
    if (by > 5.0f)
        count = count % 7;
    sink->begin();
}

// Three registers: the address of the result, `this` and `value`.
Big Node::wide(int value) {
    if (value > 5)
        count = count % 7;
    sink->take(value);
    Big big = {};
    big.words[1] = count;
    return big;
}

// Two parameters without `this`. The symbol does not say that it is static: one more
// register stays possible.
void Node::every(Node *first, int value) {
    if (value > 5)
        first->count = first->count % 7;
    first->sink->take(value);
}

// Two registers of one parameter, and a third.
void pair_of(Pair pair, Node *first) {
    if (pair.high > 5)
        first->count = first->count % 7;
    first->sink->take((int)pair.low);
}

// Outside any class: no `this`.
void visit_free(Node *first, int value) {
    if (value > 5)
        first->count = first->count % 7;
    first->sink->take(value);
}

// No C++ symbol: nothing says where the parameters end.
KEEP void visit_c(Node *first, int value) {
    if (value > 5)
        first->count = first->count % 7;
    first->sink->take(value);
}

// The symbol of this one is followed by no list: a variadic function may be
// passed anything.
void visit_more(Node *first, int value, ...) {
    if (value > 5)
        first->count = first->count % 7;
    first->sink->take(value);
}

// The low byte of a parameter, whose other bits are passed on as well.
KEEP void low_byte(Sink *sink, u64 value) {
    *(unsigned char *)&value = 1;
    sink->two(value, value != 1);
}
extern "C" void handed(Sink *sink, u64 value);
KEEP void low_byte_handed(Sink *sink, u64 value) {
    *(unsigned char *)&value = 1;
    handed(sink, value);
}

// Its callers ignore the number, and a call overwrites XMM0 before they read
// it: nothing tells it from a `void` function that leaves one there.
__attribute__((noipa, visibility("hidden"))) float scale_of(Node *node) {
    return node->scale;
}
int ignores(Node *node) {
    scale_of(node);
    node->sink->begin();
    return 3;
}
int ignores_both(Node *node) {
    scale_of(node->next);
    node->sink->begin();
    scale_of(node);
    node->sink->begin();
    return 5;
}

#else

#define SHOWN extern "C" __declspec(dllexport) __declspec(noinline)

// One parameter: `mov dl, 1` writes a byte over what the caller left.
SHOWN void turned(Sink *sink) {
    sink->flag(true);
}

SHOWN void turned_both(Sink *sink, u64 value) {
    sink->two(value, true);
}

// The byte on one path only.
SHOWN void turned_after(Sink *sink, int times) {
    if (times == 7)
        sink->begin();
    sink->flag(times != 3);
}

// The other bits of `value` are passed on.
SHOWN void low_byte(Sink *sink, u64 value) {
    sink->two((value & ~0xffull) | 1, true);
}

SHOWN void low_byte_stored(Sink *sink, u64 value) {
    *(unsigned char *)&value = 1;
    sink->two(value, true);
}

#endif
