// Ways out of a function that returns a float which end in a call that gives
// none: the C++ has no return there, and cl.exe returns after the call. Built
// by build.sh into void_callees.dll.
#define API extern "C" __declspec(dllexport)
#pragma warning(disable : 4715)
extern "C" int _fltused = 0;

struct Gun { int kind; float damage; };
struct Ops {
    void (*stop)(int);
    int (*count)(int);
    float (*width)(int);
};

float kept[4];
API __declspec(noinline) void spread(float by) { kept[0] = by * 3.0f; kept[1] = by + 1.0f; }

API float ends_in_void(const Gun *gun, const Ops *ops, int k) {
    if (k < 4) return gun->damage;
    ops->stop(k);
}

API float ends_in_int(const Gun *gun, const Ops *ops, int k) {
    if (k < 4) return gun->damage;
    ops->count(k);
}

API float ends_in_own(const Gun *gun, int k) {
    if (k < 4) return gun->damage;
    spread(gun->damage);
}

// The callee gives the result.
API float ends_in_float(const Gun *gun, const Ops *ops, int k) {
    if (k < 4) return gun->damage;
    return ops->width(k);
}

// Another number is loaded after the call.
API float goes_on(const Gun *gun, const Ops *ops, int k) {
    ops->stop(k);
    return gun->damage;
}
