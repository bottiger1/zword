// The address of a parameter kept in the frame, given to functions that take
// pointers to other things than the frame says is there; and pointers that are
// kept in variables of another type.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define APART __attribute__((noinline))
#endif

struct Wide { int part[6]; };
struct Node { Node *next; int value; };

API int seen = 0;
API APART void count(int *k) { seen += *k; *k = 2; }
API APART void mix(unsigned *k) { seen ^= *k; *k += 3; }
API APART void step(const char **at) { seen += **at; ++*at; }
API APART void note(void *any) { seen += *(unsigned char *)any; }
API APART void whole(Wide *w) { seen += w->part[0]; w->part[0] = 1; }
API APART void number(int k) { seen += k; }

// Two types of one place.
API int both(int k) { count(&k); mix((unsigned *)&k); return k; }
// A place of eight bytes that begins with an int.
API int first(long long k) { count((int *)&k); return (int)(k >> 32) + (int)k; }
API int word(const char *s) { step(&s); step(&s); return *s; }
// Any pointer is a void *.
API int any(int k) { note(&k); return k; }
// Less than the callee may reach: no conversion makes that right.
API int less(int k, int n) { whole((Wide *)&k); return k + n; }

API int joined(const char *const *t, char *o, char mark) {
  char *p = o;
  for (; *t; t++) {
    if (p != o) *p++ = mark;
    for (const char *s = *t; *s;) *p++ = *s++;
  }
  *p = 0;
  return (int)(p - o);
}
API Node *turned(Node *h, int n) {
  Node *p = 0, *c = h;
  while (c && n > 0) { Node *t = c->next; c->next = p; p = c; c = t; n--; }
  if (h) h->next = c;
  return p ? p : h;
}
