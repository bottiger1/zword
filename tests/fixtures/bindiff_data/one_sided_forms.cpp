/* Changes that the sets of slots and offsets have to show in every form, and
   numbers that are no offset of an object. Built with -DEDIT_new for the new
   build. MORE makes other instructions there. */
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define OUT __declspec(noinline)
#else
#define API extern "C" __attribute__((noinline, noclone))
#define OUT __attribute__((noinline, noclone))
#endif
#ifdef EDIT_new
#define NEW(a, b) b
#define MORE(x) ((x) * 7 + 3)
#else
#define NEW(a, b) a
#define MORE(x) (x)
#endif
typedef long long ll;
struct List {
    ll *at, *end, *room;
    void push(ll v);
};
OUT void List::push(ll v) { if (end != room) *end++ = v; }
API ll both(List *l, ll n) { l->push(n); l->push(3); return n; }
struct P { ll pad[8]; List names, users; ll q[20]; };

/* The address of a member: names (0x40) to users (0x58). */
API void store(void *to, ll n) { *(volatile ll *)to = n; }
API void method(P *p, ll n) { p->NEW(names, users).push(MORE(n)); }
API void argument(P *p, ll n) { store(&p->NEW(names, users), MORE(n)); }
/* No address: numbers, the steps of a loop and its end. */
API ll numbers(ll a, ll b) { return NEW(a + 0x123, (b ^ a) + 0x456) * 3; }
API ll steps(const int *p, ll n) {
    ll sum = 0;
    for (ll i = 0; i < n; i += NEW(5, 7)) sum += p[i] * MORE(n);
    return sum;
}

/* Both ends of a table: gcc counts one from the other, back from the end or
   on from the start. */
static ll long_table[NEW(64, 80)];
API ll total(const ll *from, const ll *to) {
    ll sum = 0;
    while (from != to) sum += *from++;
    return sum;
}
API ll filled(ll n) { long_table[n & 63] = MORE(n); return total(long_table, long_table + NEW(64, 80)); }
API ll ends(ll n) { return total(long_table, long_table + NEW(64, 80)) + MORE(n); }

/* Where an exception is caught: q[7] (0xa8) to q[9] (0xb8). */
API int may(int x) { if (x == 99) throw 5; return x + 1; }
API int caught(P *p, int n) {
    int r = 0;
    try { r = may(n); r += may(r); } catch (int e) { p->q[NEW(7, 9)] = MORE(e); r = 2; }
    return r + (int)p->q[1];
}
/* Only a buffer in the frame grows. */
API void fill(char *to, int n) { for (int i = 0; i < n; i++) to[i] = (char)i; }
API int frame(int n) {
    char buffer[NEW(40, 200)];
    int r = 0, t = n * 3;
    fill(buffer, sizeof buffer);
    try { r = may(n); } catch (int e) { r = e * t + buffer[3]; t = MORE(e); }
    return r + t + buffer[1];
}

/* A switch and arrays, which lie elsewhere in the new build. */
#ifdef EDIT_new
API ll filler(ll x) {
    ll r = 1;
    for (ll i = 0; i < x; i++) r = r * 12345 + (r >> 7) + i % 11;
    return r;
}
extern "C" {
#ifdef _MSC_VER
__declspec(dllexport)
#endif
int grown[40] = {1, 2, 3};
}
#endif
static int table[16] = {3, 1, 4, 1, 5, 9, 2, 6};
API int choice(int k, int n) {
    switch (k) {
    case 0: return n * 3;
    case 1: return may(n) + 7;
    case 2: return n / 3;
    case 3: return n ^ 99;
    case 4: return may(n << 3);
    case 5: return NEW(21, 22) * MORE(n);
    case 6: return n * n;
    }
    return 1;
}
API int array(ll i, int n) {
    for (int k = 0; k < n; k++) table[k] += table[k * i & 15];
    return NEW(1, 2);
}

/* A member is added in front of x: three functions show it. Five others, with
   other instructions, go from a (0x20) to b (0x28), as far. */
struct S {
    ll h[4], a, b, c, d;
#ifdef EDIT_new
    ll added;
#endif
    ll x;
};
API ll moved_1(S *s) { return s->x * 3; }
API ll moved_2(S *s) { return s->x * 5; }
API ll moved_3(S *s) { return s->x * 9; }
API ll real_1(S *s, ll n) { return s->NEW(a, b) + MORE(n); }
API ll real_2(S *s, ll n) { return s->NEW(a, b) ^ MORE(n); }
API ll real_3(S *s, ll n) { return s->NEW(a, b) - MORE(n); }
API ll real_4(S *s, ll n) { return s->NEW(a, b) | MORE(n); }
API ll real_5(S *s, ll n) { return s->NEW(a, b) & MORE(n); }
