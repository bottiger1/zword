/* cold_twin.c: functions reached through a table, two and two of the same
   code, whose rare path gcc, guided by a profile, moves to a .cold part of
   two instructions that returns by itself. The four parts are the same
   code, too short to match by it: they return 0, or, with PLACES, each the
   address of an object of zeros of its own that nothing else names. mark
   tells the first two from each other, and with ALONE the code of tw_b is
   no other's. EDIT changes what the part of tw_b returns: 1, or with
   PLACES the object of tw_c (and tw_c's that of tw_b). TRAIN builds the run that writes the profile: it takes no rare path. */
#ifdef PLACES
typedef long value;
#else
typedef int value;
#endif
static long obj_a[2], obj_b[2], obj_c[2], obj_d[2];
#if defined(PLACES) && defined(EDIT)
#define RARE_A (long)obj_a
#define RARE_B (long)obj_c
#define RARE_C (long)obj_b
#define RARE_D (long)obj_d
#elif defined(PLACES)
#define RARE_A (long)obj_a
#define RARE_B (long)obj_b
#define RARE_C (long)obj_c
#define RARE_D (long)obj_d
#else
#define RARE_A 0
#ifdef EDIT
#define RARE_B 1
#else
#define RARE_B 0
#endif
#define RARE_C 0
#define RARE_D 0
#endif

typedef value (*visit)(const long *, int);
#define F(NAME, AT, RARE)                              \
    static value NAME(const long *p, int n, visit v)   \
    {                                                  \
        if (!p[AT]) return RARE;                       \
        return v(p + p[AT], n);                        \
    }

F(tw_a, 2, RARE_A)
static value mark(const long *p, int n) { return (n ^ 21) - p[1]; }
#ifdef ALONE
F(tw_b, 3, RARE_B)
#else
F(tw_b, 2, RARE_B)
#endif
F(tw_c, 1, RARE_C)
F(tw_d, 1, RARE_D)

value (*const tw_table[])(const long *, int, visit) = {tw_a, tw_b, tw_c, tw_d};
const visit tw_mark = mark;

#ifdef TRAIN
int main(void)
{
    static const long full[8] = {1, 1, 1, 1, 1, 1, 1, 1};
    volatile long sum = 0;
    for (int i = 0; i < 1000; i++)
        for (int k = 0; k < 4; k++) sum += tw_table[k](full, i, tw_mark);
    return 0;
}
#endif
