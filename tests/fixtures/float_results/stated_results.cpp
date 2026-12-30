// Results the code also uses otherwise: with a prototype that states a float
// or a double, what XMM0 holds at each return is the result. Built by build.sh
// into stated_results.dll (MSVC) and stated_results.so (GCC).
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART static __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define API extern "C" __attribute__((visibility("default")))
#define APART static __attribute__((noipa))
#endif

struct Vec { float x, y, z; };
struct Gun { int kind; float damage; };

// The returned number is a term of both sums that are stored after it.
API float filter_step(float *z, const float *c, float x) {
    float y = c[0] * x + z[0];
    z[0] = c[1] * x - c[3] * y + z[1];
    z[1] = c[2] * x - c[4] * y;
    return y;
}

// The loop reads the parameter it returns, on some calls as it came.
API float wrap_turn(float a) {
    while (a > 180) a -= 360;
    while (a < -180) a += 360;
    return a;
}

// A plain field, one of which a function that returns nothing may read as
// a volatile one.
API float gun_damage(const Gun *gun) { return gun->damage; }

// The stored number is the result.
API double keep_scaled(double *out, double x) {
    double y = x * 0.75;
    *out = y;
    return y;
}

int seen;
APART void note(int what) { seen += what; }

// One way returns a constant, the other what was compared and stored.
API float clamp_gun(Gun *gun, float most) {
    if (!gun) return -1.0f;
    float left = gun->damage;
    if (left > most) left = most;
    gun->damage = left;
    return left;
}

APART float dot(const Vec *a, const Vec *b) { return a->x * b->x + a->y * b->y + a->z * b->z; }

// The result is the callee's, which returns a float and writes no RAX. The
// frame keeps the call from being a jump.
API float squared_edge(const Vec *a, const Vec *b, Vec *out) {
    Vec e = {b->x - a->x, b->y - a->y, b->z - a->z};
    *out = e;
    return dot(&e, &e);
}

// Returns an int: what the store leaves in XMM0 is no result.
API int store_sum(float *out, float a, float b) {
    float sum = a * b + 1.0f;
    *out = sum;
    note(1);
    return sum > 2.0f ? 3 : 4;
}

// Its code is a return alone: the parameter is the result.
API float same(float x) { return x; }
