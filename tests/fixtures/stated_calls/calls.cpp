// Calls whose function a user may state or name: through the slots of a
// class with pure functions, through a pointer, in a part of a function that
// stands apart from it, and of an import, whose function the image says.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)
#define RARE __declspec(noinline)
extern "C" __declspec(dllimport) unsigned long GetTickCount(void);
#define NOW() ((int)GetTickCount())
// The runtime's class, for the type information of the classes below.
class type_info {
public:
    virtual ~type_info();
    void *data;
};
type_info::~type_info() {}
void operator delete(void *, unsigned long long) {}
#else
#define API extern "C" __attribute__((visibility("default")))
#define APART __attribute__((noipa))
#define RARE __attribute__((noipa, cold))
extern "C" __attribute__((visibility("default"))) int time_now(void);
#define NOW() time_now()
#endif

API int noted;
int noted;
APART static void note(int n) { noted += n; }

// The routine the slots of pure functions hold, as a runtime linked into the
// image has it.
#ifdef _MSC_VER
extern "C" void __fastfail(unsigned int);
#pragma intrinsic(__fastfail)
#pragma warning(disable : 4645 4646)
__declspec(noreturn) APART static void stop() {
    for (;;)
        __fastfail(7);
}
extern "C" int __cdecl _purecall(void) {
    note(25);
    stop();
}
#else
extern "C" __attribute__((visibility("hidden"), noreturn)) void __cxa_pure_virtual(void) {
    note(25);
    __builtin_trap();
}
#endif

struct Shape {
    int k;
    Shape *next;
    APART Shape(int n);
    virtual int area(int n) = 0;
    virtual int rim(int n) = 0;
    virtual int rank(int n);
};
API Shape *last;
Shape *last;
APART Shape::Shape(int n) : k(n), next(last) { last = this; }
int Shape::rank(int n) { return n + k * 9; }
struct Square : Shape {
    int side;
    APART Square(int n) : Shape(n), side(n * 2) {}
    int area(int n) override { return side * side + n; }
    int rim(int n) override { return side * 4 - n; }
};
struct Circle : Shape {
    int radius;
    APART Circle(int n) : Shape(n), radius(n) {}
    int area(int n) override { return radius * radius * 3 + n; }
    int rim(int n) override { return radius * 6 - n; }
    int rank(int n) override { return n - radius; }
};
API int make(int n) {
    Square square(n);
    Circle circle(n + 1);
    note(last->rank(n));
    return noted;
}
API int drive(Shape *s, int n) { return s->area(n) + s->rim(n) * 3 + s->rank(n); }
// The variable that walks the list has a pointer to a shape throughout.
API int walk(int n) {
    int sum = 0;
    for (Shape *s = last; s; s = s->next) {
        sum += s->area(n);
        if (s->rank(1))
            sum += s->k;
    }
    return sum;
}

typedef int (*Step)(int);
API APART int twice(int n) { return n * 2 + noted; }
API APART int third(int n) { return n / 3 - noted; }
// The loop has unwind information of its own from MSVC.
API int spread(Step step, int n) {
    if (noted > n)
        return n;
    int sum = 0;
    for (int i = 0; i < n; i++) {
        sum += third(i);
        sum ^= step(i + sum);
        sum += step(sum);
    }
    return sum * n;
}
RARE static void seldom(int n) { noted -= n; }
// g++ puts what it takes for rare in a part apart.
API int rarely(Step step, int n) {
    if (n > 1000) {
        seldom(n);
        noted += step(n);
        seldom(step(noted));
    }
    return n * 2 + noted;
}
API int ticks(int n) {
    int sum = NOW();
    sum ^= NOW() * 3;
    return sum + n;
}
// Only the low half of `n` counts.
API int low_half(int n, int *to) {
    to[0] = n;
    to[1] = n * 3;
    return n;
}
