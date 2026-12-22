/* data_graph.c: constant data whose pointers meet at one object, or at two
   that hold the same.
   1: as below. 2: each g_ function's data has a pointer to the copy of an
   object in place of the object. 3: only the k_ objects are defined in
   another order. 4: a number that g_first, g_word and g_text do not read
   themselves differs in the objects l_first, l_word and l_text point to. */
#ifdef _MSC_VER
#define N __declspec(noinline)
#define API __declspec(dllexport)
#else
#define N __attribute__((noinline))
#define API
#endif
#define COPY (EDIT == 2)
typedef long long L;

/* A table: which entries are one object. */
struct op { L cost, kind; };
static const struct op op_a = { 3, 4 }, op_b = { 3, 4 };
static const struct op *const table[3] = { &op_a, COPY ? &op_b : &op_a, &op_b };
API N const void *g_table(int i) { return table[i]; }

/* A ring that comes back to its head, or to a copy of it. */
struct st { L cost; const struct st *next; };
static const struct st idle, busy, idle2;
static const struct st done = { 3, COPY ? &idle2 : &idle };
static const struct st busy = { 2, &done }, idle = { 1, &busy }, idle2 = { 1, &busy };
API N L g_ring(void) {
  const struct st *s = &idle;
  L c = 0;
  do { c += s->cost; s = s->next; } while (s != &idle && c < 1000);
  return c;
}
API N const void *g_copy(void) { return &idle2; }

/* The same through a member: the pointers lead into the objects. */
struct node { const struct node *next; };
struct item { L cost; struct node node; };
static const struct item head, head2;
static const struct item last = { 5, { COPY ? &head2.node : &head.node } };
static const struct item head = { 4, { &last.node } }, head2 = { 4, { &last.node } };
API N const void *g_member(void) { return &head; }

/* A list up to a last object the code names too. */
static const struct st stop = { 9, 0 }, stop2 = { 9, 0 };
static const struct st second = { 8, COPY ? &stop2 : &stop };
static const struct st first_of[1] = { { 7, &second } };
static const struct st *const volatile start = first_of;
API N L g_list(void) {
  const struct st *s = start;
  L c = 0;
  while (s && s != &stop) { c += s->cost; s = s->next; }
  return c;
}

/* Two paths that meet at one tail, or at two. */
struct two { const struct st *left, *right; };
static const struct st tail = { 6, 0 }, tail2 = { 6, 0 };
static const struct st left = { 1, &tail }, right = { 2, COPY ? &tail2 : &tail };
static const struct two tails = { &left, &right };
API N int g_tails(void) {
  const struct two *volatile t = &tails;
  return t->left->next == t->right->next;
}

/* Two objects that hold the same, each named by one function's data. The
   names say which is which. */
static const struct op one_a = { 8, 1 }, one_b = { 8, 1 };
static const struct op *const one[1] = { &one_a };
static const struct op *const other[1] = { COPY ? &one_a : &one_b };
API N const void *k_one(void) { return one; }
API N const void *g_other(void) { return other; }

/* The same shapes, in objects laid out in another order. */
static const struct st k_idle, k_busy, k_idle2;
#if EDIT == 3
static const struct st k_idle2 = { 1, &k_busy }, k_idle = { 1, &k_busy };
static const struct op k_b = { 3, 4 }, k_a = { 3, 4 };
#else
static const struct op k_a = { 3, 4 }, k_b = { 3, 4 };
static const struct st k_idle = { 1, &k_busy }, k_idle2 = { 1, &k_busy };
#endif
static const struct st k_busy = { 2, &k_idle };
static const struct op *const k_ops[4] = { &k_a, &k_b, &k_b, &k_a };
API N const void *k_table(int i) { return k_ops[i]; }
API N const void *k_ring(void) { return &k_idle; }
API N const void *k_copy(void) { return &k_idle2; }

/* Functions of one code, whose data holds the same: x_mixed and x_other
   differ in which entries are one object, x_same and x_twin do not differ.
   Without names nothing tells the two of a pair apart but their callers. */
#define X static N const void *
static const struct op x_a = { 6, 6 }, x_b = { 6, 6 }, x_c = { 6, 7 }, x_d = { 6, 7 };
static const struct op x_e = { 6, 7 }, x_f = { 6, 7 };
static const struct op *const x_1[3] = { &x_a, &x_a, &x_b };
static const struct op *const x_2[3] = { &x_a, &x_b, &x_b };
static const struct op *const x_3[3] = { &x_c, &x_c, &x_d };
static const struct op *const x_4[3] = { &x_e, &x_e, &x_f };
X x_mixed(L i) { return *(const struct op *const volatile *)&x_1[i]; }
X x_other(L i) { return *(const struct op *const volatile *)&x_2[i]; }
X x_same(L i) { return *(const struct op *const volatile *)&x_3[i]; }
X x_twin(L i) { return *(const struct op *const volatile *)&x_4[i]; }
API N L g_calls(L i) { return (COPY ? x_other(i) : x_mixed(i)) == &op_a; }
API N L g_calls2(L i) { return (COPY ? x_mixed(i) : x_other(i)) == &op_a; }
API N L k_calls(L i) { return (EDIT == 3 ? x_twin(i) : x_same(i)) == &k_a; }
API N L k_calls2(L i) { return (EDIT == 3 ? x_same(i) : x_twin(i)) == &k_a; }

/* Objects the code reads a part of and another object points to. */
#define FAR (EDIT == 4 ? 77 : 6)
static const struct op far_first = { 5, FAR };
static struct op far_word = { 5, FAR };
static const char far_text[24] = { 'w', 'o', 'r', 'd', 's', 0, 0, 0, FAR };
struct to { const void *at; L k; };
static const struct to to_first = { &far_first, 1 }, to_word = { &far_word, 2 };
static const struct to to_text = { far_text, 3 }, to_inside = { &far_first.kind, 4 };
static const struct to to_word_inside = { &far_word.kind, 5 };
API N L g_first(void) { return *(const volatile L *)&far_first.cost; }
API N L g_word(void) { return *(volatile L *)&far_word.cost; }
API N L g_word_kind(void) { return ++*(volatile L *)&far_word.kind; }
API N L g_text(void) { return *(const volatile L *)far_text; }
API N const void *l_first(void) { return &to_first; }
API N const void *l_word(void) { return &to_word; }
API N const void *l_text(void) { return &to_text; }
API N const void *l_inside(void) { return &to_inside; }
API N const void *l_word_inside(void) { return &to_word_inside; }

/* Indirect functions of one resolver, which returns two in turn. */
#ifndef _MSC_VER
typedef L (*F)(L);
static int turn;
static N L imp1(L x) { return x + 5; }
static N L imp2(L x) { return x * 600; }
F pick(void) { return turn++ & 1 ? imp1 : imp2; }
static L get(L) __attribute__((ifunc("pick")));
static L get2(L) __attribute__((ifunc("pick")));
struct ops { F f; L k; };
static const struct ops op_get = { get, 3 }, op_get2 = { get2, 3 };
static const struct ops *const by_id[3] = { &op_get, COPY ? &op_get2 : &op_get, &op_get2 };
API N L g_runs(int i, L x) { return by_id[i]->f(x) + by_id[i]->k; }
#endif
