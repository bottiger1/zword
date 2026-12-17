/* One function tail-calls an import through the lazy PLT, whose unwind
 * entry the linker writes and which starts in the frame of the PLT's
 * first push. The PLT is no function's part. E1 makes pt_call a second
 * tail call; E2 changes only a constant of pt_other. pt_tail is the same
 * in every build. Built by build.sh; see README.md. */
extern int ext_a(int);
extern int ext_b(int);
extern int ext_c(int);
int pt_tail(int x) { return ext_a(x + 1); }
#ifdef E1
int pt_call(int x) { return ext_b(x * 2); }
#else
int pt_call(int x) { return ext_b(x) * 2; }
#endif
#ifdef E2
int pt_other(int x) { return ext_c(x) + 77; }
#else
int pt_other(int x) { return ext_c(x) + 55; }
#endif
