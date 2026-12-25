// Objects made in memory that held something else before. See README.md.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
extern "C" int _purecall() { return 0; }
#else
#define API extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif

inline void *operator new(decltype(sizeof 0), void *at) noexcept { return at; }

void *spare;
volatile int seen;

struct Plain {
    long long first;
    int second, third;
    NOINLINE Plain(int n);
};
NOINLINE Plain::Plain(int n) { first = n; second = n + 1; third = seen; }

struct Shape {
    int id, length;
    long long area;
    NOINLINE Shape(int n);
    virtual int volume();
};
NOINLINE Shape::Shape(int n) { id = n; length = seen; area = n * 2; }
int Shape::volume() { return id; }

struct Square : Shape {
    int side, depth;
    Square(int n) : Shape(n), side(n), depth(0) {}
    int volume() override;
};
int Square::volume() { return side * depth; }

struct Counted {
    int count, limit;
    Counted(int n) : count(n), limit(9) {}
    virtual int left();
};
int Counted::left() { return limit - count; }

NOINLINE void *fresh(int n) { seen = n; return (char *)spare + n; }
NOINLINE void hook(void *at) { *(char *)at += seen; }
NOINLINE void grow(Plain *plain) { plain->second += seen; }

// The memory comes from a list whose links are in it.
API Plain *reuse_plain(int n) {
    void *at = spare;
    if (!at) return nullptr;
    spare = *(void **)at;
    return new (at) Plain(n);
}
API Shape *reuse_shape(int n) {
    void *at = spare;
    spare = *(void **)at;
    int old = ((int *)at)[4];
    Square *made = new (at) Square(n);
    made->length = old;
    return made;
}
// Taken as one again after it is made: nothing more is known of the link.
API void reuse_and_grow(int n) {
    void *at = spare;
    spare = *(void **)at;
    grow(new (at) Plain(n));
}
// Its constructor is compiled in: only the table says that it is made.
API int reuse_counted(int n) {
    void *at = spare;
    seen = ((int *)at)[3];
    spare = *(void **)at;
    Counted *made = new (at) Counted(n);
    hook(made);
    return made->limit;
}
// Only stored to before the table is.
API void make_counted(int n) {
    Counted *made = new (fresh(n)) Counted(n);
    made->limit = n;
    spare = made;
}
// What takes one that was there before says what is read of it.
API void read_and_grow(int n) {
    Plain *plain = (Plain *)fresh(n);
    seen = plain->third;
    grow(plain);
}
