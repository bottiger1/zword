// The `this` of a virtual function that only vtables enter is proven; one
// that other code also enters, directly or through a function folded with
// it, is not. See README.md.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif

struct Shape {
    virtual int area() const;
    virtual int sides() const;
    virtual int width() const;
    virtual int height() const;
    int w = 2;
    int h = 3;
};

struct Square : Shape {
    int area() const override;
};

struct Named {
    virtual int code() const;
    int id = 7;
};

struct Box : Shape, Named {
    int code() const override;
    int depth = 5;
};

// Only through vtables.
int Shape::sides() const { return w * h + 3; }
int Square::area() const { return Shape::area() * 2 + 1; }
int Box::code() const { return id * depth + 11; }
int Named::code() const { return id - 13; }

// Shape::area also runs from Square::area, a direct call.
NOINLINE int Shape::area() const { return w * h; }

// Shape::width has the same code as Counter::get, which code calls
// directly; Shape::height the same as peek, whose address data holds. A
// linker that folds identical functions gives each pair one body.
int Shape::width() const { return w; }
int Shape::height() const { return h; }

struct Counter {
    void *owner;
    int n;
    NOINLINE int get() const;
};
int Counter::get() const { return n; }

static int peek(const int *words) { return words[3]; }

static Shape shape;
static Square square;
static Box box;

EXPORT int (*const peekers[])(const int *) = {peek};

EXPORT int use_counter(const Counter *counter) { return counter->get() + 1; }

EXPORT Shape *pick(int which) {
    if (which == 0)
        return &shape;
    if (which == 1)
        return &square;
    return &box;
}

EXPORT Named *named() { return &box; }

EXPORT int measure(const Shape *s, const Named *n) {
    return s->area() + s->sides() + s->width() + s->height() + n->code();
}
