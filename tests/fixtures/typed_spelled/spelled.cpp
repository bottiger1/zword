// Names with a letter outside ASCII beside names that spell its number out.
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#define NI __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define EX extern "C" __attribute__((visibility("default"), noipa))
#define NI __attribute__((noipa))
#endif

struct TÉ {
    int a;
    int b;
    virtual int one(int k);
    virtual int é(int k);
    virtual int _u00e9(int k);
};
struct T_u00c9 {
    int x;
    float y;
    int z;
    virtual int uno(int k);
    virtual int dos(int k);
};
struct Both { int cé1; int c_u00e91; };
enum Kind { mäx = 1, m_u00e4x = 2 };

int volatile sink;
int volatile gé;
int volatile g_u00e9;

NI int TÉ::one(int k) { return k + sink; }
NI int TÉ::é(int k) { return k * 3 + sink; }
NI int TÉ::_u00e9(int k) { return k * 5 - sink; }
NI int T_u00c9::uno(int k) { return k + 5 + sink; }
NI int T_u00c9::dos(int k) { return k - sink; }

// Members.
EX int m0(Both *m) { return m->cé1 - m->c_u00e91 * 2; }
EX int m1(Both *m, int k) { m->cé1 = k; return m->c_u00e91; }
// Enumerators.
EX void e0(Kind *e, int k) { e[k] = mäx; e[k + 2] = m_u00e4x; }
// Types: the members and the tables of two classes.
EX int t0(TÉ *p, T_u00c9 *q) { return p->b + q->z * 2; }
EX int v0(TÉ *p) { return p->é(3); }
EX int v1(TÉ *p) { return p->_u00e9(4); }
EX int v2(T_u00c9 *q) { return q->dos(5); }
// Parameters and globals.
EX int p0(int aéb, int a_u00e9b) { return aéb - a_u00e9b * 3; }
EX int g0() { return gé - g_u00e9 * 3; }
TÉ oneé;
T_u00c9 other;
EX void mk(void **o) { o[0] = &oneé; o[1] = &other; }
