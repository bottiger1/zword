// A virtual method folded with a free function that a static table right
// after the vtable holds; nothing refers to the table's first word, only to
// its second (`umid`). See README.md.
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

struct UW {
    void *vp;
    int a;
    int b;
    int c;
    int d;
};
static int uw(const UW *w) { return w->d * 41 + 59; }
static int uw2(const UW *w) { return w->a * 3 + 1; }
typedef int (*uwf)(const UW *);

static U uobj;
EXPORT U *make_u() { return &uobj; }
EXPORT int call_u(const U *x) { return x->u() + x->u2(); }
static const uwf utable[] = {uw, uw2};
static const uwf *volatile umid = utable + 1;
// `call_t(-1, w)` calls uw.
EXPORT int call_t(int i, const UW *w) { return umid[i](w); }
