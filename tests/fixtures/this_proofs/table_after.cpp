// A virtual method folded with a free function whose address an exported
// table holds, the table placed right after the vtable. See README.md.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif
struct U {
    virtual int u() const;
    virtual int u2() const;
    int a = 1;
    int b = 2;
    int c = 3;
    int d = 4;
};
int U::u() const { return d * 41 + 59; }
int U::u2() const { return a + 1400; }

// Not a U: a caller of `utable[0]` passes one of these.
struct UW {
    void *vp;
    int a;
    int b;
    int c;
    int d;
};
static int uw(const UW *w) { return w->d * 41 + 59; }

static U uobj;
EXPORT U *make_u() { return &uobj; }
EXPORT int call_u(const U *x) { return x->u() + x->u2(); }
EXPORT int (*const utable[])(const UW *) = {uw};

#ifdef EXE
int main() { return call_u(make_u()); }
#endif
