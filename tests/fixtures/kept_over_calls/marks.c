/* Arguments of a call that a kept register stands beside.
 * Built by build.sh; not run. */
#define NI __attribute__((noinline, noclone))
typedef long long ll;
volatile ll G;
volatile double H;
NI static ll e1(int a, ll b) { G = a; G = b; return G; }
NI static ll d4(ll q0, int q1, double q2, float q3) { H = q2; H = q3; return G; }
ll u5(ll *p, ll a) {
    ll r0 = e1((int)p[1], p[5]);
    ll r1 = e1((int)p[2], a);
    ll r2 = d4(a, (int)p[6], ((double *)p)[12], ((float *)p)[41]);
    return r0 + r1 + r2;
}
NI static ll d5(ll q0, ll q1, ll q2, int q3) { G = q0; G = q1; return q0; }
NI static ll e5(ll *p, ll a, ll *q) { G = a; return *p + *q; }
ll u6(ll *p, ll a) {
    ll kl = p[4];
    ll r0 = e5(p, a, p);
    ll r1 = e5(p, kl, p);
    ll r2 = d5(p[3], kl, a, (int)p[8]);
    return r0 + r1 + r2;
}
