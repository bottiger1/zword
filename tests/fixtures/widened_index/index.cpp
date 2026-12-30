// Elements whose index is made of a parameter of 32 bits or less with the
// other sign, or with the same: the code extends it as the index's type says.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define APART __attribute__((noinline))
#endif

struct Part { int a, b, c, d, e, f; };
struct Box { Part *list; Part *more; Part in[8]; };
enum Side { LEFT = -1, MIDDLE, RIGHT };

API int seen = 0;
API APART void put(int k) { seen += k; }

API void widened(Box *s, int j) { unsigned n = j; s->in[n].a = 1; put(3); s->in[n].c = 2; }
API void widened_far(Box *s, int j) { unsigned n = j; s->list[n].a = 1; put(3); s->list[n].c = 2; }
API void widened_next(Box *s, int j) { unsigned n = j; s->in[n + 1].a = 1; put(3); s->in[n + 1].c = 2; }
API void widened_side(Box *s, Side j) { unsigned n = j; s->in[n].a = 1; put(3); s->in[n].c = 2; }
API void widened_short(Box *s, short j) { unsigned short n = j; s->in[n].a = 1; put(3); s->in[n].c = 2; }
API void kept_sign(Box *s, int j) { s->in[j].a = 1; put(3); s->in[j].c = 2; }
API void kept_unsigned(Box *s, unsigned j) { s->in[j].a = 1; put(3); s->in[j].c = 2; }
API void signed_of_unsigned(Box *s, unsigned j) { int n = j; s->in[n].a = 1; put(3); s->in[n].c = 2; }
