// The low four bytes of a `double` result, and a `float` result. Each callee
// returns what another function left on one path.
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
struct Place { float low; float pad; double x; float y; };
extern "C" int _fltused = 0;
volatile int turn;
NI double deeper(double x) { turn = turn + 1; return x * 0.25 + turn; }
NI double wave(double x) { if (x > 2.0) { double r = deeper(x); turn = 7; return r; } return x * 0.5; }
NI double swell(double x) { if (x > 3.0) { double r = deeper(x); turn = 8; return r; } return x * 0.75; }
NI float deeper_f(float x) { turn = turn + 1; return x * 0.25f + turn; }
NI float wave_f(float x) { if (x > 2.0f) { float r = deeper_f(x); turn = 7; return r; } return x * 0.5f; }
union Parts { double whole; float low; };
EX int low_of_double(Place *p, int k) { Parts r; r.whole = wave(p->x); p->low = r.low; return k; }
EX int whole_float(Place *p, int k) { p->low = wave_f(p->y); return k; }
EX int whole_double(Place *p, int k) { p->x = swell(p->x); return k; }
