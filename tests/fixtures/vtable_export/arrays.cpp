// A table without type information, and arrays of functions beside it. See
// README.md.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
#endif
struct Shape {
    virtual int area() const;
    virtual int edges() const;
    virtual int name() const;
    int a;
};
NOINLINE int Shape::area() const { return a * 7; }
NOINLINE int Shape::edges() const { return a + 4; }
NOINLINE int Shape::name() const { return a - 9; }
EXPORT Shape *make_shape(int a) {
    Shape *shape = new Shape;
    shape->a = a;
    return shape;
}

typedef int (*step)(int);
static NOINLINE int up(int x) { return x * 3 + 1; }
static NOINLINE int down(int x) { return x * 5 - 9; }
static NOINLINE int turn(int x) { return x ^ 77; }
static const step steps[] = {up, down, turn};
static const step others[] = {turn, up};
struct Plan {
    long long count;
    const step *steps;
};
EXPORT void plan(Plan *plan) {
    plan->steps = steps;
    plan->count = 3;
}
// Without optimization the address is kept on the stack.
EXPORT int walk(int i, int x) {
    const step *local = others;
    return local[i & 1](x);
}
