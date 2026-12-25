// A number an earlier call returned, still in XMM0 at a call of a function
// without an instruction for it: `same` returns its argument, `tick` takes
// none. MSVC, with debug information.
int _fltused;
#define NI __declspec(noinline)
struct gauge { float (*read)(struct gauge *g, int which); double (*wide)(struct gauge *g); int seen; };
long ticks;
NI float same(float x) { return x; }
NI double same_wide(double x) { return x; }
NI void tick(void) { ticks++; }
NI float half(float x) { return x * 0.5f; }

float level(struct gauge *g) { return same(g->read(g, 3)) * 4.0f; }
double level_wide(struct gauge *g) { return same_wide(g->wide(g)) + 1.0; }
int level_kept(struct gauge *g) { float now = same(g->read(g, 5)); g->seen++; return now > 2.0f; }
float level_ticked(struct gauge *g) { float now = g->read(g, 7); tick(); return now; }
float level_unread(struct gauge *g) { g->read(g, 9); tick(); return 1.0f; }
float level_half(struct gauge *g) { return half(g->read(g, 11)); }
