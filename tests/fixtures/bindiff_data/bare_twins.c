/* fa and fb are one code over two tables of their own, which differ only past
 * the entry ra and rb read: without a symbol table the tables end there. EDIT
 * makes each caller call the other. */
#define INNER __attribute__((noinline, noclone)) static
#define EXPORT(n) __attribute__((visibility("default"))) int n
static const unsigned char ta[16] = {3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3};
static const unsigned char tb[16] = {3, 1, 4, 1, 5, 8, 2, 6, 5, 3, 5, 8, 9, 7, 9, 1};
INNER int fa(unsigned i) { return ta[i & 15] * 3 + ta[(i >> 4) & 15] + 7; }
INNER int fb(unsigned i) { return tb[i & 15] * 3 + tb[(i >> 4) & 15] + 7; }
EXPORT(ra)(void) { return ta[3] * 2; }
EXPORT(rb)(void) { return tb[3] * 2; }
#ifdef EDIT
#define ONE fb
#define TWO fa
#else
#define ONE fa
#define TWO fb
#endif
EXPORT(ca)(unsigned i) { return ONE(i) + 1000; }
EXPORT(cb)(unsigned i) { return TWO(i) + 2000; }
