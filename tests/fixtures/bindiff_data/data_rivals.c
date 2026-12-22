/* data_rivals.c: two pairs of functions of one code that a table names.
   Those of `alike` read tables of one shape; those of `unlike` read tables
   of equal objects that differ in which entries are one object. EDIT 2 puts
   each pair the other way round in its table. */
#define N __attribute__((noinline))
typedef long long L;
struct op { L cost, kind; };
typedef L (*F)(L, L);
static const struct op a = { 6, 6 }, b = { 6, 6 }, c = { 6, 7 }, d = { 6, 7 };
static const struct op e = { 6, 7 }, f = { 6, 7 };
static const struct op *const alike_1[3] = { &c, &c, &d };
static const struct op *const alike_2[3] = { &e, &e, &f };
static const struct op *const unlike_1[3] = { &a, &a, &b };
static const struct op *const unlike_2[3] = { &a, &b, &b };
/* Whether two entries are one object. */
#define SAME(table) \
  (*(const struct op *const volatile *)&table[i] == *(const struct op *const volatile *)&table[j])
static N L m_alike_1(L i, L j) { return SAME(alike_1); }
static N L m_alike_2(L i, L j) { return SAME(alike_2); }
static N L m_unlike_1(L i, L j) { return SAME(unlike_1) * i - j; }
static N L m_unlike_2(L i, L j) { return SAME(unlike_2) * i - j; }
#if EDIT == 2
static const F alike[2] = { m_alike_2, m_alike_1 }, unlike[2] = { m_unlike_2, m_unlike_1 };
#else
static const F alike[2] = { m_alike_1, m_alike_2 }, unlike[2] = { m_unlike_1, m_unlike_2 };
#endif
N L t_alike(L i, L j) { return alike[i & 1](i, j) + 1; }
N L t_unlike(L i, L j) { return unlike[i & 1](i, j) + 2; }
