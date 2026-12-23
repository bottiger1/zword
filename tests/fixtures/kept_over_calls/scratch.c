/* A caller keeps `p` in RCX over a call whose function takes fewer integer
 * registers than that and uses RDX only as scratch (-fipa-ra). RDX, which
 * the caller's own caller left, is no argument and no parameter.
 * Built by build.sh; not run. */
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define X __declspec(dllexport)
int _fltused = 0;
#else
#define NI __attribute__((noinline, noclone))
#define X
#endif
typedef long long ll;
volatile ll whole;
double number;
NI static ll second_kept(ll a, int b) { whole = b; return a; }
NI static ll number_kept(ll a, double x, float f) { number = x; return a; }
NI static ll no_number(ll *p, ll *q, int i) { if (q) whole = 1; return whole; }
NI static double same_number(float f, double d, ll a) { number = f; return d; }
X ll two(ll *p, ll b) { ll r = second_kept(b, (int)p[9]); return r + p[3]; }
X ll three(ll *p, ll b, double x) {
    ll r = number_kept(b, x, ((float *)p)[41]);
    return r + (ll)x + p[2];
}
X ll four(ll *p, double x, ll b) {
    return number_kept(b, x, 1.0f) + number_kept(p[1], x + 1, 2.0f) + (ll)x + b;
}
X ll five(ll *p, int i, ll a, ll b) {
    double d = ((double *)p)[11];
    ll r = no_number(p, p, i);
    double s = same_number(((float *)p)[42], d, a);
    double t = same_number(((float *)p)[42], d, b);
    return r + (ll)s + (ll)t + a;
}
