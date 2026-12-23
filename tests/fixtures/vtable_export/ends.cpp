// Two vtables whose ends are easy to misread. See README.md.
#define EXPORT extern "C" __attribute__((visibility("default")))

// `Both` is in another library: `Here` inherits its overriders of `Second`,
// so `Here`'s second table holds thunks that the loader binds by name.
struct __attribute__((visibility("default"))) First {
    virtual int first() const;
    long a;
};
struct __attribute__((visibility("default"))) Second {
    virtual int one() const;
    virtual int two() const;
    virtual int three() const;
    long b;
};
struct __attribute__((visibility("default"))) Both : First, Second {
    int one() const override;
    int two() const override;
    long c;
};
struct Here : Both {
    int first() const override;
    int three() const override;
};
int Here::first() const { return 5; }
int Here::three() const { return 7; }
EXPORT Here *make_here() { return new Here(); }

// A static array of functions follows `U`'s vtable. Code refers only to
// its second entry.
struct U {
    virtual int u() const;
    virtual int u2() const;
    int a = 1;
};
int U::u() const { return a * 41; }
int U::u2() const { return a + 1400; }
static int up(int x) { return x * 3 + 1; }
static int down(int x) { return x * 5 - 9; }
typedef int (*step)(int);
static U object;
EXPORT U *make_u() { return &object; }
static const step steps[] = {up, down};
static const step *volatile middle = steps + 1;
EXPORT int take(int i, int x) { return middle[i](x); }
