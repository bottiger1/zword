/* unit_twin_a.c and unit_twin_b.c: a static helper and the static state
 * it writes, under the same names in two units. use() lives in unit A
 * (EDIT=1) or moves to unit B (EDIT=2), with the link order swapped, so
 * it calls the other unit's helper and changes what rb() returns rather
 * than ra(). ka and kb keep each helper called from its own unit. */
#define N __attribute__((noinline))
static long state;
static N void helper(long v) { state = v + 1; }
long ka(long v) { helper(v * 7); return 1; }
long ra(void) { return state; }
#if EDIT == 1
long use(long v) { helper(v); return 5; }
#endif
