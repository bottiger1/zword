// Built with /O1: an array of the frame lies where a call with more arguments would have its fifth.
struct S { int id; float a, b, c, d; int n; };
extern "C" int _fltused = 0;
int seen;
static __declspec(noinline) int step(S *s, int a) { seen += a; return s->n + a; }
static __declspec(noinline) void keep(int *p) { seen += *p; }

// `first` is read only through an index the compiler takes from the frame
// pointer, so its stores must stay in the text.
extern "C" __declspec(dllexport) int pick(S *s, int k) {
    int p = s->n;
    int keys[5];
    for (int j = 0; j < 5; j++) keys[j] = k ^ j;
    float first[4] = {s->a, s->b, s->c, s->d};
    keep(&p);
    int i = step(s, p);
    float last[4] = {s->b, s->a, s->c, first[s->id & 3]};
    int t = step(s, k);
    s->d = last[k & 3];
    return t + i + keys[2];
}
