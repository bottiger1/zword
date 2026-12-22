/* ht_idle picks the next state from a constant table, whose first entries are
   its own address, and ends in a tail call through a static pointer: that
   jump reads no table. The edit (-DEDIT) changes a number behind the
   entries, which ht_idle reads. */
#define N __attribute__((noinline, noclone))
#ifdef EDIT
#define K 6
#else
#define K 5
#endif
typedef int (*ht_state)(int);
int ht_out;
static int ht_first(int a) { return a * 3; }
static int ht_second(int a) { return a * 5; }
static ht_state ht_hook = ht_first;
void ht_set(int c) { ht_hook = c ? ht_second : ht_first; }
int ht_idle(int a);
static const struct {
  ht_state next[2];
  long delay[2];
} ht_states = {{ht_idle, ht_idle}, {K, 3}};
ht_state ht_now;
N int ht_idle(int a) {
  ht_now = ht_states.next[a & 1];
  ht_out = ht_states.delay[a > 5];
  return ht_hook(a + 1);
}
int ht_main(int c) {
  if (c > 5) ht_set(c);
  ht_idle(c);
  return ht_out;
}
