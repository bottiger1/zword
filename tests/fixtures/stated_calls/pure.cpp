// The routine in the slots of pure functions, as the runtimes linked into an
// image have it: `_purecall` of Microsoft's calls a handler and ends the
// process, `__cxa_pure_virtual` of libstdc++ writes a message.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)
#define NEVER __declspec(noreturn)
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
#define NEVER __attribute__((noreturn))
#endif

API int noted;
int noted;
APART static void note(int n) { noted += n; }

#ifdef _MSC_VER
extern "C" void __fastfail(unsigned int);
#pragma intrinsic(__fastfail)
#pragma warning(disable : 4645 4646 4715 4716)
__declspec(noreturn) APART static void stop() {
    for (;;)
        __fastfail(7);
}
typedef void (*Handler)();
Handler chosen;
APART static Handler handler() { return chosen; }
extern "C" int __cdecl _purecall(void) {
    if (Handler own = handler())
        own();
    stop();
}
#else
NEVER APART static void stop() { __builtin_trap(); }
APART static void print(int file, const char *text, int size) { note(file + text[size - 1]); }
extern "C" __attribute__((visibility("hidden"), noreturn)) void __cxa_pure_virtual(void) {
    print(2, "pure virtual method called\n", 27);
    stop();
}
#endif

struct Shape {
    int k;
    APART Shape(int n);
    virtual int area(int n) = 0;
};
API Shape *last;
Shape *last;
APART Shape::Shape(int n) : k(n) { last = this; }
struct Square : Shape {
    APART Square(int n) : Shape(n) {}
    int area(int n) override { return k * k + n; }
};
API int make(int n) {
    Square square(n);
    return last->k + noted;
}
API int drive(Shape *s, int n) { return s->area(n) * 3; }
