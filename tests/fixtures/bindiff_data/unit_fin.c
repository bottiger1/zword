/* unit_fin.c: one of several units built from this file (UNIT names
   it): the unit's own static object, a static function that frees it,
   named alike in every unit (as a header many units include defines
   them), and the unit's own initializer, which passes that function on
   (`lea <its own copy>; jmp <shared>`). The linker puts the initializers
   together and the functions they pass on together after them, as a
   compiler's startup sections have it; a counter of the unit's own that
   two functions read with constants of the unit's own. PAD=1 gives unit 2
   an array before its object, so the objects after it move. */
#define CAT2(a, b) a##b
#define CAT(a, b) CAT2(a, b)
static long obj[4];

extern void uf_free(long *);
extern void uf_reg(void (*)(void));

__attribute__((section(".text.hot"))) static void fin(void)
{
    uf_free(obj);
}

#if PAD && UNIT == 2
static long pad[32];
long uf_touch(int k) { return pad[k & 31]++; }
#endif

__attribute__((constructor, section(".text.startup"))) static void CAT(uf_init_, UNIT)(void)
{
    uf_reg(fin);
}

static int hits;
int CAT(uf_get_, UNIT)(void) { return hits + UNIT * 7; }
void CAT(uf_put_, UNIT)(int x) { hits = x - UNIT * 5; }
