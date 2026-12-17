/* cold_tally.c: functions whose rare paths gcc moves into .cold parts
   that read tables of a symbol's size, so the parts' pairs rest on that
   assumption; EDIT changes only ct_other. */
static const int ct_tab[8] = {3, 1, 4, 1, 5, 9, 2, 6};
static const int ct_tab2[8] = {2, 7, 1, 8, 2, 8, 1, 8};
__attribute__((noinline, cold)) void ct_rare(int v) { __asm__ volatile("" ::"r"(v)); }
int ct_up(int i)
{
    if (__builtin_expect(i > 100, 0)) {
        ct_rare(ct_tab[i & 7]);
        ct_rare(ct_tab[(i >> 3) & 7] + i);
        return ct_tab[(i >> 6) & 7];
    }
    return i + 1;
}
int ct_down(int i)
{
    if (__builtin_expect(i < -100, 0)) {
        ct_rare(ct_tab2[i & 7] * 3);
        ct_rare(ct_tab2[(i >> 4) & 7] - i);
        return ct_tab2[(i >> 5) & 7];
    }
    return i - 1;
}
#ifdef EDIT
int ct_other(int i) { return i * 5; }
#else
int ct_other(int i) { return i * 3; }
#endif
