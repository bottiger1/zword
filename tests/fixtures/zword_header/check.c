/* Every x86 helper of include/zword.h against the machine: the SSE ones
 * against reference.c, the integer ones against the instruction itself.
 * Prints a line per helper that differs, and the counts. */
#include <setjmp.h>
#include "zr_runtime.h"
#include "zword.h"
int printf(const char *, ...);
struct zr_regs zr_entry;
static jmp_buf stopped;
static const char *reason;
void zr_stop(const char *why) {
    reason = why;
    longjmp(stopped, 1);
}

struct Row {
    const char *name;
    int form, lane;
    void *run;
};
extern const struct Row reference_rows[];
extern const int reference_count;
unsigned reference_run(int row, const void *a, const void *b, void *out, unsigned csr);

static int checked, wrong;
static uint64_t state = 0x9e3779b97f4a7c15ULL;
static uint64_t next(void) {
    state ^= state << 13, state ^= state >> 7, state ^= state << 17;
    return state * 0x2545f4914f6cdd1dULL;
}

/* Zeros, one, halves that round, the largest and smallest normal numbers,
 * denormals, infinities, quiet and signalling NaNs with payloads, and the
 * edges of the integer conversions. */
static const uint32_t SINGLES[] = {
    0, 0x80000000, 0x3f800000, 0xbf800000, 0x3f000000, 0x40200000, 0xc0200000, 0x3fc00000, 0x7f7fffff, 0xff7fffff,
    0x00800000, 0x80800000, 1, 0x80000001, 0x007fffff, 0x807fffff, 0x7f800000, 0xff800000, 0x7fc00000, 0xffc00000,
    0x7fc12345, 0xffc54321, 0x7f812345, 0xff854321, 0x4f000000, 0xcf000000, 0x4effffff, 0x5f000000, 0xdf000000};
static const uint64_t DOUBLES[] = {
    0, 0x8000000000000000, 0x3ff0000000000000, 0xbff0000000000000, 0x3fe0000000000000, 0x4004000000000000,
    0xc004000000000000, 0x3ff8000000000000, 0x7fefffffffffffff, 0xffefffffffffffff, 0x0010000000000000,
    0x8010000000000000, 1, 0x8000000000000001, 0x000fffffffffffff, 0x7ff0000000000000, 0xfff0000000000000,
    0x7ff8000000000000, 0xfff8000000000000, 0x7ff8123456789abc, 0xfff8cba987654321, 0x7ff0123456789abc,
    0xfff0cba987654321, 0x41dfffffffc00000, 0x41e0000000000000, 0xc1e0000000000000, 0x43e0000000000000,
    0xc3e0000000000000, 0x47efffffe0000000, 0x3690000000000000, 0x3ff0000010000000};
#define COUNT(a) (sizeof(a) / sizeof(a)[0])

/* Four or two lanes, each drawn on its own; now and then one value in all. */
static zw_u128 lanes(int lane) {
    uint64_t kind = next();
    if (lane != 32 && lane != 64) return (zw_u128)next() << 64 | next();
    zw_u128 v = 0;
    for (int at = 0; at < 128; at += lane) {
        uint64_t one = next();
        if ((next() & 7) < 5) one = lane == 32 ? SINGLES[one % COUNT(SINGLES)] : DOUBLES[one % COUNT(DOUBLES)];
        else if (one & 1) /* near one: sums and products that round */
            one = lane == 32 ? (one >> 8 & 0x80ffffff) | 0x3f000000 : (one >> 1 & 0x801fffffffffffff) | 0x3fe0000000000000;
        v |= (zw_u128)(lane == 32 ? (uint32_t)one : one) << at;
    }
    if ((kind & 31) == 0) v = zw_repeat(lane, 128, v);
    return v;
}

static void show(zw_u128 v) { printf(" %016llx%016llx", (uint64_t)(v >> 64), (uint64_t)v); }

static void floats(void) {
    static const unsigned CONTROL[] = {0x1f80, 0x3f80, 0x5f80, 0x7f80, 0x9f80, 0x1fc0, 0x9fc0, 0xffc0};
    for (int row = 0; row < reference_count; row++) {
        const struct Row *r = &reference_rows[row];
        volatile int bad = 0;
        checked++;
        for (volatile int round = 0; round < 4000 && !bad; round++) {
            zw_u128 a = lanes(r->form == 'x' || r->form == 'f' ? (r->name[14] == '3' ? 32 : 64) : 0), b = lanes(r->lane);
            unsigned csr = CONTROL[round % COUNT(CONTROL)] | (round & 64 ? 0x21 : 0);
            zw_u128 want = 0, got;
            unsigned after = reference_run(row, &a, &b, &want, csr) & 0x3f;
            zw_state s = {.src = b, .xmm7 = a, .mxcsr = csr & 0xffc0, .mxcsr_status = csr & 0x3f,
                          .set = ZW_HAS(src) | ZW_HAS(mxcsr) | ZW_HAS(mxcsr_status)};
            if (r->form == 'x' || r->form == 'f') s.set |= ZW_HAS(xmm7);
            if (setjmp(stopped)) {
                printf("STOP %s: %s\n", r->name, reason);
                bad = 1;
                continue;
            }
            zw_state o = zw_effect(r->name, s);
            got = r->form == 'g' ? o.rax : r->form == 'f' ? o.flags : o.xmm3;
            if (got != want || o.mxcsr_status != after) {
                printf("WRONG %s mxcsr=%x a,b,machine,header", r->name, csr);
                show(a), show(b), show(want), show(got);
                printf(" status %x %x\n", after, (unsigned)o.mxcsr_status);
                bad = 1;
            }
        }
        wrong += bad;
    }
}

/* A name the header does not know, or without its operation, must stop. */
static void stops(void) {
    static const char *const NAMES[] = {
        "x86_float_bits32", "x86_float_bits64", "x86_fused_multiply_add_bits32", "x86_float_bits32_packed",
        "x86_float_bits32_packed_add_later", "x86_float_bits32_some_add", "x86_float_bits64_packed_reciprocal_approx",
        "x86_float_bits32_widen", "x86_float_bits64_narrow", "x86_float_bits64_from_signed",
        "x86_float_bits64_integer_bits64_packed_to_signed", "x86_float_packed_add", "x86_rotate_carry_bits32"};
    for (volatile unsigned i = 0; i < COUNT(NAMES); i++) {
        checked++;
        if (setjmp(stopped)) continue;
        zw_effect(NAMES[i], (zw_state){.src = 1, .xmm0 = 1, .rcx = 1, .set = ZW_HAS(src) | ZW_HAS(xmm0)});
        printf("NO STOP %s\n", NAMES[i]);
        wrong++;
    }
}

/* ------------------------------------------------ the integer helpers */
#define ALL 0x8d5
#define SZP 0xc4
static int helper(const char *name, int bits, uint64_t a, uint64_t b, uint64_t want, uint64_t got, uint64_t flags,
                  uint64_t given, uint64_t defined) {
    if (want == got && !((flags ^ given) & defined)) return 0;
    printf("WRONG %s%d a=%llx b=%llx machine %llx/%llx header %llx/%llx\n", name, bits, a, b, want, flags & defined, got,
           given & defined);
    wrong++;
    return 1;
}
static uint64_t edge(void) {
    static const uint64_t E[] = {0, 1, 2, 0x7f, 0x80, 0xff, 0x7fff, 0x8000, 0xffff, 0x7fffffff, 0x80000000, 0xffffffff,
                                 0x7fffffffffffffff, 0x8000000000000000, 0xffffffffffffffff};
    uint64_t v = next();
    return v & 1 ? E[(v >> 8) % COUNT(E)] : v & 2 ? next() : next() >> (v >> 8 & 63);
}
#define FLAGS_IN "pushq %[p]; popfq; "
#define FLAGS_OUT "; pushfq; popq %[f]"
/* One instruction with a register operand in place and a second one. */
#define RUN(ins, T, x, y, con, prev, f) \
    __asm__ volatile(FLAGS_IN ins " %[b], %[a]" FLAGS_OUT : [a] "+q"(x), [f] "=r"(f) : [b] con(y), [p] "r"((uint64_t)(prev)) : "cc")
#define RUN1(ins, T, x, prev, f) \
    __asm__ volatile(FLAGS_IN ins " %[a]" FLAGS_OUT : [a] "+q"(x), [f] "=r"(f) : [p] "r"((uint64_t)(prev)) : "cc")
#define ROUNDS 3000
#define LOOP for (int i = 0; i < ROUNDS; i++)
#define TWO(ins, sfx, T, bits, RULE, OP, defined, with_carry)                                                 \
    checked++;                                                                                                \
    LOOP {                                                                                                    \
        T a = (T)edge(), b = (T)edge(), x = a;                                                                \
        uint64_t prev = (next() & ALL) | 2, f;                                                                \
        RUN(ins sfx, T, x, b, "q", prev, f);                                                                  \
        zw_u128 args[] = {0, a, b, prev};                                                                     \
        zw_u128 v = zw_bin(OP, bits, a, (zw_u128)b + (with_carry ? prev & 1 : 0));                            \
        if (helper(ins, bits, a, b, x, (uint64_t)v, f, zw_flags(RULE, OP, bits, 3, args), defined)) break;    \
    }
#define ONE(ins, sfx, T, bits, RULE, OP)                                                                      \
    checked++;                                                                                                \
    LOOP {                                                                                                    \
        T a = (T)edge(), x = a;                                                                               \
        uint64_t prev = (next() & ALL) | 2, f;                                                                \
        RUN1(ins sfx, T, x, prev, f);                                                                         \
        zw_u128 args[] = {0, a, 1, prev};                                                                     \
        if (helper(ins, bits, a, 1, x, (uint64_t)zw_bin(OP, bits, a, 1), f, zw_flags(RULE, OP, bits, 3, args), ALL)) break; \
    }
/* Shifts and rotates by CL: what the SDM leaves undefined is not compared. */
#define TURN(ins, sfx, T, bits, RULE, OP, rotate)                                                             \
    checked++;                                                                                                \
    LOOP {                                                                                                    \
        T a = (T)edge(), x = a;                                                                               \
        uint8_t c = (uint8_t)next();                                                                          \
        int n = c & (bits == 64 ? 63 : 31);                                                                   \
        uint64_t prev = (next() & ALL) | 2, f, known = n == 0 ? ALL : rotate ? SZP | 0x10 | 1 : SZP | 1;      \
        if (n == 1) known |= 0x800;                                                                           \
        if (!rotate && n >= bits && OP != ZW_OP_X86_SHIFT_ARITHMETIC_RIGHT) known &= ~1ULL;                   \
        RUN(ins sfx, T, x, c, "c", prev, f);                                                                  \
        zw_u128 args[] = {0, a, c, prev};                                                                     \
        if (helper(ins, bits, a, c, x, (uint64_t)zw_bin(OP, bits, a, rotate ? (zw_u128)n : c), f,             \
                   zw_flags(RULE, OP, bits, 3, args), known)) break;                                          \
    }
/* DX:AX style multiply and divide on a register operand. */
#define WIDE(ins, sfx, T, bits, name)                                                                         \
    checked++;                                                                                                \
    LOOP {                                                                                                    \
        uint64_t a = edge(), d = next(), m = edge(), ra = a, rd = d, f;                                       \
        __asm__ volatile(ins sfx " %[m]" FLAGS_OUT : "+a"(ra), "+d"(rd), [f] "=r"(f) : [m] "r"((T)m) : "cc"); \
        zw_state o = zw_effect(name, (zw_state){.rax = a, .rdx = d, .rcx = m, .set = ZW_HAS(rax) | (bits == 8 ? 0 : ZW_HAS(rdx)) | ZW_HAS(rcx)}); \
        if (bits == 8) o.rdx = rd;                                                                            \
        if (helper(ins " low ", bits, a, m, ra, o.rax, f, o.flags, 0x801) ||                                  \
            helper(ins " high ", bits, a, m, rd, o.rdx, 0, 0, 0)) break;                                      \
    }
#define DIVIDE(ins, sfx, T, S, bits, name, is_signed)                                                         \
    checked++;                                                                                                \
    LOOP {                                                                                                    \
        /* A dividend that is divisor * quotient + remainder does not fault. */                               \
        T m = (T)(edge() | 1), q = (T)edge();                                                                 \
        zw_u128 n = is_signed ? (zw_u128)((int128_t)(S)m * (S)(q >> 1)) : (zw_u128)m * q;                     \
        uint64_t a = bits == 8 ? (next() & ~0xffffULL) | (uint16_t)n : (next() & ~(uint64_t)(T)~0ULL) | (T)n; \
        uint64_t d = bits == 8 ? next() : (next() & ~(uint64_t)(T)~0ULL) | (T)(n >> (bits & 127));            \
        uint64_t ra = a, rd = d;                                                                              \
        __asm__ volatile(ins sfx " %[m]" : "+a"(ra), "+d"(rd) : [m] "r"(m) : "cc");                           \
        zw_state o = zw_effect(name, (zw_state){.rax = a, .rdx = d, .src = m, .set = ZW_HAS(rax) | (bits == 8 ? 0 : ZW_HAS(rdx)) | ZW_HAS(src)}); \
        if (bits == 8) o.rdx = rd;                                                                            \
        if (helper(ins " quotient ", bits, a, m, ra, o.rax, 0, 0, 0) ||                                       \
            helper(ins " remainder ", bits, a, m, rd, o.rdx, 0, 0, 0)) break;                                 \
    }
#define SCAN(ins, sfx, mod, T, bits, name, defined, zero_stops)                                               \
    checked++;                                                                                                \
    LOOP {                                                                                                    \
        uint64_t v = edge(), into = next(), r = into, f;                                                      \
        if (zero_stops && !(T)v) continue;                                                                    \
        __asm__ volatile(ins sfx " %" mod "[s], %" mod "[r]" FLAGS_OUT : [r] "+r"(r), [f] "=r"(f) : [s] "r"(v) : "cc"); \
        zw_state o = zw_effect(name, (zw_state){.src = (T)v, .r9 = into, .set = ZW_HAS(src) | (bits == 16 ? ZW_HAS(r9) : 0)}); \
        if (helper(ins, bits, v, into, r, o.rax, f, o.flags, defined)) break;                                 \
    }
#define FIELD(ins, sfx, T, bits, OP, order)                                                                   \
    checked++;                                                                                                \
    LOOP {                                                                                                    \
        T a = (T)edge(), b = (T)(next() & 1 ? next() & 0x4f4f : edge()), x;                                   \
        __asm__ volatile(ins sfx order : [x] "=r"(x) : [a] "r"(a), [b] "r"(b) : "cc");                        \
        if (helper(ins, bits, a, b, x, (uint64_t)zw_bin(OP, bits, a, b), 0, 0, 0)) break;                     \
    }
#define INTEGERS(sfx, T, S, bits)                                                                             \
    static void integers##bits(void) {                                                                        \
        TWO("add", sfx, T, bits, ZW_RULE_X86_ADD, ZW_OP_ADD, ALL, 0)                                          \
        TWO("adc", sfx, T, bits, ZW_RULE_X86_ADD_CARRY, ZW_OP_ADD, ALL, 1)                                    \
        TWO("sub", sfx, T, bits, ZW_RULE_X86_SUBTRACT, ZW_OP_SUBTRACT, ALL, 0)                                \
        TWO("sbb", sfx, T, bits, ZW_RULE_X86_SUBTRACT_BORROW, ZW_OP_SUBTRACT, ALL, 1)                         \
        TWO("and", sfx, T, bits, ZW_RULE_X86_LOGIC, ZW_OP_AND, SZP | 0x801, 0)                                \
        TWO("or", sfx, T, bits, ZW_RULE_X86_LOGIC, ZW_OP_OR, SZP | 0x801, 0)                                  \
        TWO("xor", sfx, T, bits, ZW_RULE_X86_LOGIC, ZW_OP_XOR, SZP | 0x801, 0)                                \
        ONE("inc", sfx, T, bits, ZW_RULE_X86_INCREMENT, ZW_OP_ADD)                                            \
        ONE("dec", sfx, T, bits, ZW_RULE_X86_DECREMENT, ZW_OP_SUBTRACT)                                       \
        TURN("shl", sfx, T, bits, ZW_RULE_X86_SHIFT, ZW_OP_X86_SHIFT_LEFT, 0)                                 \
        TURN("shr", sfx, T, bits, ZW_RULE_X86_SHIFT, ZW_OP_X86_SHIFT_RIGHT, 0)                                \
        TURN("sar", sfx, T, bits, ZW_RULE_X86_SHIFT, ZW_OP_X86_SHIFT_ARITHMETIC_RIGHT, 0)                     \
        TURN("rol", sfx, T, bits, ZW_RULE_X86_ROTATE, ZW_OP_ROTATE_LEFT, 1)                                   \
        TURN("ror", sfx, T, bits, ZW_RULE_X86_ROTATE, ZW_OP_ROTATE_RIGHT, 1)                                  \
        WIDE("mul", sfx, T, bits, "x86_wide_multiply_bits" #bits)                                             \
        WIDE("imul", sfx, T, bits, "x86_wide_multiply_bits" #bits "_signed")                                  \
        DIVIDE("div", sfx, T, S, bits, "x86_divide_bits" #bits, 0)                                            \
        DIVIDE("idiv", sfx, T, S, bits, "x86_divide_bits" #bits "_signed", 1)                                 \
    }
INTEGERS("b", uint8_t, int8_t, 8)
INTEGERS("w", uint16_t, int16_t, 16)
INTEGERS("l", uint32_t, int32_t, 32)
INTEGERS("q", uint64_t, int64_t, 64)
#define SCANS(sfx, mod, T, bits)                                                                              \
    TWO("imul", sfx, T, bits, ZW_RULE_X86_SIGNED_MULTIPLY, ZW_OP_MULTIPLY, 0x801, 0)                          \
    SCAN("bsf", sfx, mod, T, bits, "x86_bit_count_forward_scan_bits" #bits, 0x40, 1)                          \
    SCAN("bsr", sfx, mod, T, bits, "x86_bit_count_reverse_scan_bits" #bits, 0x40, 1)                          \
    SCAN("popcnt", sfx, mod, T, bits, "x86_bit_count_population_bits" #bits, ALL, 0)                          \
    if (newer) {                                                                                              \
        SCAN("lzcnt", sfx, mod, T, bits, "x86_bit_count_leading_zeros_bits" #bits, 0x41, 0)                   \
        SCAN("tzcnt", sfx, mod, T, bits, "x86_bit_count_trailing_zeros_bits" #bits, 0x41, 0)                  \
    }
#define FIELDS(sfx, T, bits)                                                                                  \
    FIELD("bextr", sfx, T, bits, ZW_OP_X86_BIT_FIELD_EXTRACT, " %[b], %[a], %[x]")                            \
    FIELD("bzhi", sfx, T, bits, ZW_OP_X86_ZERO_HIGH_BITS, " %[b], %[a], %[x]")                                \
    FIELD("pdep", sfx, T, bits, ZW_OP_BIT_DEPOSIT, " %[b], %[a], %[x]")                                       \
    FIELD("pext", sfx, T, bits, ZW_OP_BIT_EXTRACT, " %[b], %[a], %[x]")

static void conditions(void) {
#define COND(cc, CC)                                                                                          \
    checked++;                                                                                                \
    LOOP {                                                                                                    \
        uint64_t f = (next() & ALL) | 2;                                                                      \
        uint8_t r;                                                                                            \
        __asm__ volatile("pushq %[p]; popfq; set" cc " %[r]" : [r] "=q"(r) : [p] "r"(f) : "cc");              \
        if (helper("set" cc, 0, f, 0, r, zw_x86_cond(CC, f), 0, 0, 0)) break;                                 \
    }
    COND("o", ZW_CC_O) COND("no", ZW_CC_NO) COND("b", ZW_CC_B) COND("ae", ZW_CC_AE) COND("e", ZW_CC_E)
    COND("ne", ZW_CC_NE) COND("be", ZW_CC_BE) COND("a", ZW_CC_A) COND("s", ZW_CC_S) COND("ns", ZW_CC_NS)
    COND("p", ZW_CC_P) COND("np", ZW_CC_NP) COND("l", ZW_CC_L) COND("ge", ZW_CC_GE) COND("le", ZW_CC_LE)
    COND("g", ZW_CC_G)
}

/* String stores and moves, up and down, over ranges that overlap. */
static void strings(void) {
#define STRING(ins, name, size, moves)                                                                        \
    checked++;                                                                                                \
    LOOP {                                                                                                    \
        unsigned char x[256], y[256];                                                                         \
        for (int k = 0; k < 256; k++) x[k] = y[k] = (unsigned char)next();                                    \
        uint64_t at = 96 + next() % 32, to = 96 + next() % 32, n = next() % 8, v = next(), down = next() & 1; \
        uint64_t si = (uint64_t)(x + at), di = (uint64_t)(x + to), c = n;                                     \
        if (down) __asm__ volatile("std; rep " ins "; cld" : "+S"(si), "+D"(di), "+c"(c) : "a"(v) : "memory", "cc"); \
        else __asm__ volatile("rep " ins : "+S"(si), "+D"(di), "+c"(c) : "a"(v) : "memory", "cc");            \
        zw_state o = zw_effect(name, (zw_state){.rax = v, .rcx = n, .rsi = (uint64_t)(y + at), .rdi = (uint64_t)(y + to), \
            .df = down, .set = ZW_HAS(rcx) | ZW_HAS(rdi) | ZW_HAS(df) | (moves ? ZW_HAS(rsi) : ZW_HAS(rax))}); \
        int differs = 0;                                                                                      \
        for (int k = 0; k < 256; k++) differs |= x[k] != y[k];                                                \
        if (helper(ins, (int)down, n, 0, 0, (uint64_t)differs, 0, 0, 0) ||                                    \
            helper(ins " rdi", (int)down, n, 0, di - (uint64_t)x, o.rdi - (uint64_t)y, 0, 0, 0) ||            \
            helper(ins " rsi", (int)down, n, 0, si - (uint64_t)x, o.rsi - (uint64_t)y, 0, 0, 0) ||            \
            helper(ins " rcx", (int)down, n, 0, c, o.rcx, 0, 0, 0)) break;                                    \
    }
    STRING("stosb", "x86_string_element_bits8_store_count", 1, 0)
    STRING("stosw", "x86_string_element_bits16_store_count", 2, 0)
    STRING("stosl", "x86_string_element_bits32_store_count", 4, 0)
    STRING("stosq", "x86_string_element_bits64_store_count", 8, 0)
    STRING("movsb", "x86_string_element_bits8_move_count", 1, 1)
    STRING("movsw", "x86_string_element_bits16_move_count", 2, 1)
    STRING("movsl", "x86_string_element_bits32_move_count", 4, 1)
    STRING("movsq", "x86_string_element_bits64_move_count", 8, 1)
}

int main(void) {
    floats();
    stops();
    if (setjmp(stopped)) {
        printf("STOP in an integer helper: %s\n", reason);
        wrong++;
    } else {
        unsigned a = 7, b, c = 0, d, e = 0x80000001u, eb, ec = 0, ed;
        __asm__ volatile("cpuid" : "+a"(a), "=b"(b), "+c"(c), "=d"(d));
        __asm__ volatile("cpuid" : "+a"(e), "=b"(eb), "+c"(ec), "=d"(ed));
        int newer = (b >> 3 & 1) && (b >> 8 & 1) && (ec >> 5 & 1); /* BMI1, BMI2, LZCNT */
        integers8(), integers16(), integers32(), integers64();
        SCANS("w", "w", uint16_t, 16)
        SCANS("l", "k", uint32_t, 32)
        SCANS("q", "q", uint64_t, 64)
        if (newer) {
            FIELDS("l", uint32_t, 32)
            FIELDS("q", uint64_t, 64)
        } else printf("the processor lacks BMI: not checked\n");
        conditions();
        strings();
    }
    printf("checked %d wrong %d\n", checked, wrong);
    return wrong != 0;
}
