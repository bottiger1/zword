// The cold part of `loop` is two instructions, `b = 0` and the jump back into
// the loop, where r10 and rax still hold variables of the loop. Its unwind row
// is a function's, as `loop` keeps no frame. `tail` ends in a call.
#define NI __attribute__((noinline))
#define HIDDEN __attribute__((visibility("hidden")))
HIDDEN int count;
HIDDEN unsigned long long sum;
HIDDEN float numbers[16] = {1, 2, 3, 4, 5, 6, 7, 8};
static NI __attribute__((noclone, cold)) void rare(int a) { sum ^= a * 5; count++; }
static NI void add(int a) { sum += a; }
int loop(int k, int m) {
    int a = k, b = k + m, c = k * 4;
    for (int w = 0; w < (k & 3); w++) {
        if ((a = (int)((unsigned)c >> 2)) < 3) {
            if (numbers[b & 15] == numbers[a & 15]) goto x;
            if ((unsigned)b >= 80u) goto x;
            b = a >> 2;
        } else if (a & 27) {
        x:
            add(b);
        }
        a = a ^ c;
        rare(c);
    }
    return a ^ b ^ c;
}
static NI int mix(int a, int b) { count += a; return b * count; }
int tail(int k, int m) { count = m; return mix(m, k); }
