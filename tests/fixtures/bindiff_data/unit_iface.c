/* unit_iface.c: one of several units built from this file (UNIT names
   it): the unit's own copies of two static objects, of the two functions
   that return them and of an entry that points to those, named alike in
   every unit (as a header many units include defines them), which the
   unit's constructor passes on; the units from LAST on have a counter
   two functions read. PAD=1 gives unit 2 an array before its objects, so the
   objects after it move; EDIT=1 changes unit 3's copy of a function. */
#define CAT2(a, b) a##b
#define CAT(a, b) CAT2(a, b)
struct S { long v[4]; };
static struct S one, two;

static void *make_one(void)
{
#if EDIT && UNIT == 3
    one.v[0]++;
#endif
    return &one;
}

static void *make_two(void) { return &two; }

static struct E { void *(*make[2])(void); int unit; } entry = { { make_one, make_two }, UNIT };
extern void ui_reg(struct E *);

#if PAD && UNIT == 2
static long pad[32];
long ui_touch(int k) { return pad[k & 31]++; }
#endif

__attribute__((constructor)) static void CAT(ui_init_, UNIT)(void)
{
    ui_reg(&entry);
}

#if UNIT >= LAST
static int hits;
int CAT(ui_get_, UNIT)(void) { return hits; }
void CAT(ui_put_, UNIT)(int x) { hits = x; }
#endif
