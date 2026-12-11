/* Functions whose two builds (-DEDIT_prefix) differ in one instruction
   prefix only. nc, nj: an indirect call or jump through a nocf_check
   pointer (notrack, with -fcf-protection=branch). lk: lock add. sg: a
   gs-relative read. hl: xacquire lock add (-mhle). rp: rep stosb. */
#define KEEP __attribute__((noinline, visibility("default")))
#ifdef EDIT_prefix
typedef void (*fp_t)(void) __attribute__((nocf_check));
#else
typedef void (*fp_t)(void);
#endif
int cnt, cnt2;
KEEP void nc(fp_t f) { f(); __asm__ volatile("" ::: "memory"); }
KEEP void nj(fp_t f) { f(); }
#ifdef EDIT_prefix
KEEP void lk(void) { __atomic_fetch_add(&cnt, 1, __ATOMIC_RELAXED); }
KEEP int sg(int __seg_gs *p) { return *p; }
KEEP void hl(void) { __atomic_fetch_add(&cnt2, 1, __ATOMIC_ACQUIRE | __ATOMIC_HLE_ACQUIRE); }
KEEP int rp(char *d, int n) { __asm__ volatile("rep stosb" : "+D"(d), "+c"(n) : "a"(0) : "memory"); return n; }
#else
KEEP void lk(void) { cnt += 1; }
KEEP int sg(int *p) { return *p; }
KEEP void hl(void) { __atomic_fetch_add(&cnt2, 1, __ATOMIC_ACQUIRE); }
KEEP int rp(char *d, int n) { __asm__ volatile("stosb" : "+D"(d), "+c"(n) : "a"(0) : "memory"); return n; }
#endif
