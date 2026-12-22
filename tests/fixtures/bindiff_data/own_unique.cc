// own_unique.cc: readers of a variable the library defines, o_u: "inline"
// (g++ makes it STB_GNU_UNIQUE, or weak with -fno-gnu-unique), or not
// (PLAIN). The readers are the same in every build.
#ifdef PLAIN
int o_u = 5;
#else
inline int o_u = 5;
#endif
struct pair { void *a, *b; };
extern "C" {
int u_cmp(int *p) { return p == &o_u; }
long u_sub(int *p) { return p - &o_u; }
int *u_take(void) { return &o_u; }
int u_read(void) { return o_u * 7; }
void u_pair(pair *p) { p->a = &o_u; p->b = &o_u; }
void u_push(void (*f)(int, int, int, int, int, int, void *)) { f(1, 2, 3, 4, 5, 6, &o_u); }
}
