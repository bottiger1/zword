/* unit_init.c: one of several units built from this file (UNIT names it,
   SIZE sizes its object): a static object only the unit's constructor
   passes on, and a static counter two functions read, each named the same
   in every unit. EDIT=2 changes the constructor of unit 2. */
#define CAT2(a, b) a##b
#define CAT(a, b) CAT2(a, b)
struct S { long v[SIZE]; };
static struct S s;
static int hits;
extern void ui_reg(void *, int);

__attribute__((constructor)) static void CAT(ui_init_, UNIT)(void)
{
#if defined(EDIT) && EDIT == 2 && UNIT == 2
    ui_reg(&s, 100 + UNIT);
#else
    ui_reg(&s, UNIT);
#endif
}

int CAT(ui_get_, UNIT)(void) { return hits; }
void CAT(ui_put_, UNIT)(int x) { hits = x; }
