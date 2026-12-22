/* data_floor.c: constant data that a limit may cut anywhere. EDIT 2 changes
   the number of one entry of `ring`, which has more entries than a group
   compares by default; EDIT 3 that of the last object of `chain`; EDIT 4 one
   entry of `mask`, and EDIT 5 one of `kept`, both of which data points to
   as well. */
#ifdef _MSC_VER
#define N __declspec(noinline)
#define SHOWN __declspec(dllexport) N
#define HIDDEN
#else
#define N __attribute__((noinline))
#define SHOWN N
#define HIDDEN __attribute__((visibility("hidden")))
#endif
typedef long long L;
struct node { L number; const struct node *next; };
struct hold { L number; const struct node *start; };
struct deep { const struct hold *hold; };
struct link { L number; const struct link *next; };
struct to { const L *numbers; L number; };
extern HIDDEN const struct node ring[300], kept[30];
extern HIDDEN const struct hold hold, hold_kept;
extern HIDDEN const struct deep deep;
extern HIDDEN const struct link chain, chain_2, chain_3, chain_4;
extern HIDDEN const L mask[16];
extern HIDDEN const struct to to_mask;
#define R(i) { (i) == 20 && EDIT == 2 ? 1000 : (i) * 3 + 1, &ring[((i) + 1) % 300] }
#define K(i) { (i) == 7 && EDIT == 5 ? 2000 : (i) * 5 + 2, &kept[((i) + 1) % 30] }
#define TEN(X, i) X(i), X(i + 1), X(i + 2), X(i + 3), X(i + 4), X(i + 5), X(i + 6), X(i + 7), X(i + 8), X(i + 9)
#define FIFTY(X, i) TEN(X, i), TEN(X, i + 10), TEN(X, i + 20), TEN(X, i + 30), TEN(X, i + 40)
const struct deep deep = { &hold };
const struct hold hold = { 3, &ring[20] };
const struct node ring[300] = { FIFTY(R, 0), FIFTY(R, 50), FIFTY(R, 100), FIFTY(R, 150), FIFTY(R, 200), FIFTY(R, 250) };
const struct hold hold_kept = { 4, &kept[7] };
const struct node kept[30] = { TEN(K, 0), TEN(K, 10), TEN(K, 20) };
const struct link chain = { 1, &chain_2 }, chain_2 = { 2, &chain_3 }, chain_3 = { 3, &chain_4 };
const struct link chain_4 = { EDIT == 3 ? 40 : 4, 0 };
const struct to to_mask = { mask, 6 };
const L mask[16] = { 1, 3, 7, 15, 31, EDIT == 4 ? 60 : 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767, 65535 };
SHOWN const void *w_ring(void) { return ring; }
SHOWN const void *w_hold(void) { return &hold; }
SHOWN const void *w_deep(void) { return &deep; }
SHOWN L w_first(int i) { return (&hold)[i].start->number; }
SHOWN const void *w_kept(void) { return kept; }
SHOWN const void *w_hold_kept(void) { return &hold_kept; }
SHOWN const void *w_chain(void) { return &chain; }
SHOWN const void *w_chain_2(void) { return &chain_2; }
SHOWN const void *w_chain_3(void) { return &chain_3; }
SHOWN L w_mask(int i) { return mask[i & 15]; }
SHOWN const void *w_to_mask(void) { return &to_mask; }
/* Two functions of one code, which nothing but a name tells apart. */
static N L read_1(int i) { return (&hold)[i].start->number; }
static N L read_2(int i) { return (&hold_kept)[i].start->number; }
SHOWN L w_reads(int i) { return read_1(i) + 1; }
SHOWN L w_reads_kept(int i) { return read_2(i) * 7; }
