/* Reads a thread-local variable of tls_def.c; EDIT_tread reads tb in
 * place of ta. */
extern __thread int ta, tb, tz, tarr[8];
__attribute__((noinline)) int t_tls(void) {
#ifdef EDIT_tread
    return tb;
#else
    return ta;
#endif
}
__attribute__((noinline)) int t_zero(void) { return tz; }
__attribute__((noinline)) int t_arr(int i) { return tarr[i & 7]; }
