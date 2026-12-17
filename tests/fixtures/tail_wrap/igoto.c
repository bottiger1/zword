/* ig_owner has a gcc cold part. ig_run, an interpreter loop dispatching
   with computed goto, has rare op blocks that gcc moves to ig_run.cold,
   right after ig_owner.cold; only the indirect dispatch enters them, so
   no decoding reaches their bytes. Each passes KEY to a cold logger
   ("mov $KEY,%edi": bf eb b0 00 00), whose bytes eb b0 read as a short
   jump back into ig_owner.cold. EDIT changes KEY only, to bytes that
   read as no jump. ig_owner and its part are the same in both builds.
   With SIZED, ig_owner's rare block also reads ig_w, a table in .rodata
   that no build changes, whose symbol gives its size, and its message is
   one of more than three characters. */
#ifdef EDIT
#define KEY 0xb0ea
#else
#define KEY 0xb0eb
#endif
__attribute__((noreturn, cold)) void ig_die(const char *, int);
__attribute__((cold)) void ig_log(int, int, int, int);
extern int ig_ext(int);
#ifdef SIZED
static const int ig_w[4] = { 3, 1, 4, 1 };
#define IG_SIZED(i, n, s) ig_log(ig_w[(i) & 3], i, n, s)
#define IG_TEXT "negative"
#else
#define IG_SIZED(i, n, s) ((void)0)
#define IG_TEXT "neg"
#endif
int ig_owner(int *p, int n)
{
    int s = 0;
    for (int i = 0; i < n; i++) {
        if (__builtin_expect(p[i] < 0, 0)) {
            ig_log(p[i], i, n, s);
            ig_log(i, s, n, p[i]);
            ig_log(s, n, i, p[i] + 1);
            IG_SIZED(i, n, s);
            ig_die(IG_TEXT, i);
        }
        s += ig_ext(p[i]);
    }
    return s;
}
int ig_run(const unsigned char *code, int acc)
{
    static void *ops[] = { &&op_add, &&op_sub, &&op_r1, &&op_r2, &&op_r3, &&op_end };
    goto *ops[*code++];
op_add: acc += ig_ext(acc); goto *ops[*code++];
op_sub: acc -= *code++; goto *ops[*code++];
op_r1: ig_log(KEY, acc, 1, 2); acc ^= 7; goto *ops[*code++];
op_r2: ig_log(KEY, acc, 3, 4); acc ^= 9; goto *ops[*code++];
op_r3: ig_log(KEY, acc, 5, 6); acc ^= 11; goto *ops[*code++];
op_end: return acc;
}
