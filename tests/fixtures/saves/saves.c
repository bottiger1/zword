/* Saves of registers into frame slots whose address also derives other
   stack addresses, and a slot pushed only to align the stack. Built by
   build.sh with gcc (frame pointers kept) and zig cc. Never run. */
#include <stdint.h>
#include <string.h>
#define N __attribute__((noinline, visibility("default")))
extern void fill(char *p, int n);
extern int probe(void *p);
extern void apply(void *p, int k);
/* RBP points at its own saved copy and indexes a local array by an index
   bounded to the array. */
N int fp_buf(void *o, int k) {
    char buf[512];
    memset(buf, 0, sizeof buf);
    fill(buf, k);
    return probe(o) + buf[k & 511];
}
/* RSP lowered by a variable size right after the pushes. */
N int vla(void *o, int n) {
    char buf[n];
    fill(buf, n);
    return probe(o) + buf[n / 2];
}
/* Two values kept across calls: clang pushes RAX to keep the stack
   aligned, a slot nothing reads. */
N void keep_two(char *w, int k) {
    apply(w, k);
    apply(w, k + 1);
}
/* The frame address handed to a call: RBP's saved copy is reachable. */
N int frame_out(void *o) {
    return probe(__builtin_frame_address(0)) + probe(o);
}
/* A 64-byte aligned local beside an alloca: gcc realigns the stack
   before the pushes, which store into the realigned frame. */
N int realigned(void *o, int k) {
    char buf[64] __attribute__((aligned(64)));
    char *v = __builtin_alloca(k);
    fill(buf, k);
    fill(v, k);
    return probe(o) + buf[k & 63] + v[1];
}
/* The frame pointer indexed by a variable: fp[0] is RBP's saved copy, so
   its save is read and stays shown. */
N long fp_index(int i) {
    long *fp = __builtin_frame_address(0);
    char buf[64];
    fill(buf, i);
    return fp[i] + buf[i & 63];
}
/* Variable indexes from the frame pointer that reach RBP's saved copy
   from below it or by bytes: fp[i - 1] at i == 1, p[i] at i == 2, byte
   i in 0..8, and a loop counter walking up from -2. */
N long fp_below(int i) {
    long *fp = __builtin_frame_address(0);
    char buf[64];
    fill(buf, i);
    return fp[i - 1] + buf[i & 63];
}
N long fp_lowered(int i) {
    long *p = (long *)__builtin_frame_address(0) - 2;
    char buf[64];
    fill(buf, i);
    return p[i] + buf[i & 63];
}
N long fp_bytes(int i) {
    char *fp = __builtin_frame_address(0);
    char buf[64];
    fill(buf, i);
    return fp[i] + buf[i & 63];
}
N long fp_walk(int n) {
    long *fp = __builtin_frame_address(0);
    char buf[64];
    fill(buf, n);
    long sum = 0;
    for (int i = -2; i < n; i++)
        sum += fp[i];
    return sum + buf[1];
}
/* A pointer one slot above the frame pointer indexed back down to RBP's
   saved copy (p[i - 1] at i == 0), and one two slots below it kept in a
   volatile local, read back from the frame and indexed (v[2]). At -O0
   every pointer is kept in a frame slot and read back. */
N long fp_raised(int i) {
    long *p = (long *)__builtin_frame_address(0) + 1;
    char buf[64];
    fill(buf, i);
    return p[i - 1] + buf[i & 63];
}
N long fp_kept(int i) {
    long *volatile v = (long *)__builtin_frame_address(0) - 2;
    char buf[64];
    fill(buf, i);
    return v[i] + buf[i & 63];
}
/* Stores that may overwrite RBP's saved copy: through the frame pointer by
   an index, through the frame pointer kept in a volatile local, and by a
   callee handed the frame pointer. */
extern void set0(long *p, long x);
N void fp_store(int i, long x) {
    long *fp = __builtin_frame_address(0);
    char buf[64];
    fill(buf, i);
    fp[i] = x + buf[i & 63];
}
N void fp_kept_store(int i, long x) {
    long *volatile v = __builtin_frame_address(0);
    char buf[64];
    fill(buf, i);
    v[0] = x + buf[i & 63];
}
N void fp_handed(int i, long x) {
    char buf[64];
    fill(buf, i);
    set0(__builtin_frame_address(0), x + buf[i & 63]);
}
/* Stores that may write the return address, one slot above RBP's saved
   copy: through the frame address kept in a volatile local (v[1]), and
   by the index of fp_store above. A store into a local array by an index
   bounded to it reaches neither. */
N void ret_kept(long x) {
    void **volatile v = __builtin_frame_address(0);
    v[1] = (void *)x;
}
N void buf_store(int i, long x) {
    char buf[64];
    fill(buf, i);
    buf[i & 63] = (char)x;
    fill(buf, i);
}
/* A store into a local array by an index of unknown range: valid source
   keeps it within the array. */
N void buf_index(int i, long x) {
    long buf[8];
    fill((char *)buf, i);
    buf[i] = x;
    fill((char *)buf, i);
}
/* The same through the array's address kept in a volatile local and read
   back. */
N void buf_kept(int i, long x) {
    long buf[8];
    long *volatile v = buf;
    fill((char *)buf, i);
    v[i] = x;
    fill((char *)buf, i);
}
/* A buffer joined with the frame address cut to 32 bits and extended
   back, which gives the address again when the stack lies below 4 GB. */
N void buf_trunc(int c, long i, long x) {
    long buf[8];
    fill((char *)buf, (int)i);
    long *p = c ? buf : (long *)(uintptr_t)(uint32_t)(uintptr_t)__builtin_frame_address(0);
    p[i] = x;
    fill((char *)buf, (int)i);
}
/* The array's address as a callee hands it back. */
extern long *handed(long *p);
N void buf_handed(long i, long x) {
    long buf[8];
    fill((char *)buf, (int)i);
    long *p = handed(buf);
    p[i] = x;
    fill((char *)buf, (int)i);
}
