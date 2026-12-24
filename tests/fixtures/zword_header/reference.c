/* What each SSE helper of include/zword.h must compute: the instruction
 * itself, as the compiler's own intrinsic gives it (GCC, Clang or MSVC).
 * This file knows nothing of the header. `a` is the prior value of the
 * register, `b` the source; both are 16 bytes. */
#ifdef _MSC_VER
#include <intrin.h>
#define NOINLINE __declspec(noinline)
#else
#include <immintrin.h>
#define NOINLINE __attribute__((noinline))
#endif

#ifdef __cplusplus
#define SHARED extern "C"
#else
#define SHARED
#endif

typedef unsigned long long u64;
/* The result: 16 bytes of an XMM register, or an integer or flags in the
 * low eight. */
typedef void (*Run)(const float *a, const float *b, float *out);

#define PS(p) _mm_loadu_ps(p)
#define PD(p) _mm_loadu_pd((const double *)(p))
#define SI(p) _mm_loadu_si128((const __m128i *)(p))
#define S(name, value) \
    static NOINLINE void name(const float *a, const float *b, float *out) { (void)a; (void)b; _mm_storeu_ps(out, value); }
#define D(name, value) \
    static NOINLINE void name(const float *a, const float *b, float *out) { (void)a; (void)b; _mm_storeu_pd((double *)out, value); }
#define I(name, value) \
    static NOINLINE void name(const float *a, const float *b, float *out) { (void)a; (void)b; _mm_storeu_si128((__m128i *)out, value); }
#define G(name, value) \
    static NOINLINE void name(const float *a, const float *b, float *out) { (void)a; *(u64 *)out = (value); }
/* CF, PF and ZF as the SDM gives them for less, equal, greater, unordered.
 * What the `lt` and `eq` intrinsics return for a NaN differs between
 * compilers, so the unordered case comes from CMPORDSS/SD, which raises
 * nothing (U)COMISS does not raise; volatile keeps both comparisons, and with
 * them their exception flags. */
#define C(name, load, kind, type, mask)                                                        \
    static NOINLINE void name(const float *a, const float *b, float *out) {                    \
        u64 f = 0x40;                                                                          \
        volatile int greater = _mm_##kind##gt_##type(load(a), load(b));                                 \
        volatile int less = _mm_##kind##gt_##type(load(b), load(a));                                    \
        if (!(mask(_mm_cmpord_##type(load(a), load(b))) & 1)) f = 0x45;                        \
        else if (greater) f = 0;                                                               \
        else if (less) f = 1;                                                                  \
        *(u64 *)out = f;                                                                       \
    }

#define BOTH(op, ps, pd) S(ps##_, _mm_##ps(PS(a), PS(b))) D(pd##_, _mm_##pd(PD(a), PD(b)))
BOTH(add, add_ss, add_sd)
BOTH(sub, sub_ss, sub_sd)
BOTH(mul, mul_ss, mul_sd)
BOTH(div, div_ss, div_sd)
BOTH(min, min_ss, min_sd)
BOTH(max, max_ss, max_sd)
#ifdef _MSC_VER
BOTH(add, add_ps, add_pd)
BOTH(mul, mul_ps, mul_pd)
#else
/* GCC and Clang compute these intrinsics with `+` and `*` and may swap the
 * operands, which gives the other of two NaNs: the instruction as written. */
#define FIXED(name, load, store, type, ins)                                                    \
    static NOINLINE void name(const float *a, const float *b, float *out) {                    \
        type x = load(a), y = load(b);                                                         \
        __asm__(ins " %1, %0" : "+x"(x) : "x"(y));                                             \
        store;                                                                                 \
    }
FIXED(add_ps_, PS, _mm_storeu_ps(out, x), __m128, "addps")
FIXED(mul_ps_, PS, _mm_storeu_ps(out, x), __m128, "mulps")
FIXED(add_pd_, PD, _mm_storeu_pd((double *)out, x), __m128d, "addpd")
FIXED(mul_pd_, PD, _mm_storeu_pd((double *)out, x), __m128d, "mulpd")
#endif
BOTH(sub, sub_ps, sub_pd)
BOTH(div, div_ps, div_pd)
BOTH(min, min_ps, min_pd)
BOTH(max, max_ps, max_pd)
BOTH(addsub, addsub_ps, addsub_pd)
BOTH(hadd, hadd_ps, hadd_pd)
BOTH(hsub, hsub_ps, hsub_pd)
S(sqrt_ss_, _mm_move_ss(PS(a), _mm_sqrt_ss(PS(b))))
D(sqrt_sd_, _mm_sqrt_sd(PD(a), PD(b)))
S(sqrt_ps_, _mm_sqrt_ps(PS(b)))
D(sqrt_pd_, _mm_sqrt_pd(PD(b)))
S(rcp_ss_, _mm_move_ss(PS(a), _mm_rcp_ss(PS(b))))
S(rsqrt_ss_, _mm_move_ss(PS(a), _mm_rsqrt_ss(PS(b))))
S(rcp_ps_, _mm_rcp_ps(PS(b)))
S(rsqrt_ps_, _mm_rsqrt_ps(PS(b)))
D(widen_, _mm_cvtss_sd(PD(a), PS(b)))
S(narrow_, _mm_cvtsd_ss(PS(a), PD(b)))
D(widen_pd_, _mm_cvtps_pd(PS(b)))
S(narrow_ps_, _mm_cvtpd_ps(PD(b)))
S(from32_ss_, _mm_cvtsi32_ss(PS(a), *(const int *)b))
S(from64_ss_, _mm_cvtsi64_ss(PS(a), *(const long long *)b))
D(from32_sd_, _mm_cvtsi32_sd(PD(a), *(const int *)b))
D(from64_sd_, _mm_cvtsi64_sd(PD(a), *(const long long *)b))
S(from_ps_, _mm_cvtepi32_ps(SI(b)))
D(from_pd_, _mm_cvtepi32_pd(SI(b)))
I(to_ps_, _mm_cvtps_epi32(PS(b)))
I(to_pd_, _mm_cvtpd_epi32(PD(b)))
I(tot_ps_, _mm_cvttps_epi32(PS(b)))
I(tot_pd_, _mm_cvttpd_epi32(PD(b)))
G(to32_ss_, (unsigned)_mm_cvtss_si32(PS(b)))
G(to64_ss_, (u64)_mm_cvtss_si64(PS(b)))
G(to32_sd_, (unsigned)_mm_cvtsd_si32(PD(b)))
G(to64_sd_, (u64)_mm_cvtsd_si64(PD(b)))
G(tot32_ss_, (unsigned)_mm_cvttss_si32(PS(b)))
G(tot64_ss_, (u64)_mm_cvttss_si64(PS(b)))
G(tot32_sd_, (unsigned)_mm_cvttsd_si32(PD(b)))
G(tot64_sd_, (u64)_mm_cvttsd_si64(PD(b)))
C(ucomi_ss_, PS, ucomi, ss, _mm_movemask_ps)
C(ucomi_sd_, PD, ucomi, sd, _mm_movemask_pd)
C(comi_ss_, PS, comi, ss, _mm_movemask_ps)
C(comi_sd_, PD, comi, sd, _mm_movemask_pd)

/* The effect's name, how the text gives it (x: an XMM register and `src`,
 * s: `src` alone with an XMM result, g: `src` alone with an integer result,
 * f: an XMM register and `src` with flags), the lane type and the run. */
struct Row {
    const char *name;
    int form, lane;
    Run run;
};
#ifdef __cplusplus
extern "C" const struct Row reference_rows[];
extern "C" const int reference_count;
#endif
const struct Row reference_rows[] = {
#define LANES(op, ss, sd) {"x86_float_bits32_" op, 'x', 32, ss}, {"x86_float_bits64_" op, 'x', 64, sd},
    LANES("add", add_ss_, add_sd_)
    LANES("subtract", sub_ss_, sub_sd_)
    LANES("multiply", mul_ss_, mul_sd_)
    LANES("divide", div_ss_, div_sd_)
    LANES("minimum", min_ss_, min_sd_)
    LANES("maximum", max_ss_, max_sd_)
    LANES("square_root", sqrt_ss_, sqrt_sd_)
    LANES("packed_add", add_ps_, add_pd_)
    LANES("packed_subtract", sub_ps_, sub_pd_)
    LANES("packed_multiply", mul_ps_, mul_pd_)
    LANES("packed_divide", div_ps_, div_pd_)
    LANES("packed_minimum", min_ps_, min_pd_)
    LANES("packed_maximum", max_ps_, max_pd_)
    LANES("packed_add_subtract", addsub_ps_, addsub_pd_)
    LANES("packed_horizontal_add", hadd_ps_, hadd_pd_)
    LANES("packed_horizontal_subtract", hsub_ps_, hsub_pd_)
    {"x86_float_bits32_packed_square_root", 's', 32, sqrt_ps_},
    {"x86_float_bits64_packed_square_root", 's', 64, sqrt_pd_},
    {"x86_float_bits32_reciprocal_approx", 'x', 32, rcp_ss_},
    {"x86_float_bits32_reciprocal_sqrt_approx", 'x', 32, rsqrt_ss_},
    {"x86_float_bits32_packed_reciprocal_approx", 's', 32, rcp_ps_},
    {"x86_float_bits32_packed_reciprocal_sqrt_approx", 's', 32, rsqrt_ps_},
    {"x86_float_bits64_widen", 'x', 32, widen_},
    {"x86_float_bits32_narrow", 'x', 64, narrow_},
    {"x86_float_bits64_packed_widen", 's', 32, widen_pd_},
    {"x86_float_bits32_packed_narrow", 's', 64, narrow_ps_},
    {"x86_float_bits32_integer_bits32_from_signed", 'x', 0, from32_ss_},
    {"x86_float_bits32_integer_bits64_from_signed", 'x', 0, from64_ss_},
    {"x86_float_bits64_integer_bits32_from_signed", 'x', 0, from32_sd_},
    {"x86_float_bits64_integer_bits64_from_signed", 'x', 0, from64_sd_},
    {"x86_float_bits32_integer_bits32_packed_from_signed", 's', 0, from_ps_},
    {"x86_float_bits64_integer_bits32_packed_from_signed", 's', 0, from_pd_},
    {"x86_float_bits32_integer_bits32_packed_to_signed", 's', 32, to_ps_},
    {"x86_float_bits64_integer_bits32_packed_to_signed", 's', 64, to_pd_},
    {"x86_float_bits32_integer_bits32_packed_to_signed_truncate", 's', 32, tot_ps_},
    {"x86_float_bits64_integer_bits32_packed_to_signed_truncate", 's', 64, tot_pd_},
    {"x86_float_bits32_integer_bits32_to_signed", 'g', 32, to32_ss_},
    {"x86_float_bits32_integer_bits64_to_signed", 'g', 32, to64_ss_},
    {"x86_float_bits64_integer_bits32_to_signed", 'g', 64, to32_sd_},
    {"x86_float_bits64_integer_bits64_to_signed", 'g', 64, to64_sd_},
    {"x86_float_bits32_integer_bits32_to_signed_truncate", 'g', 32, tot32_ss_},
    {"x86_float_bits32_integer_bits64_to_signed_truncate", 'g', 32, tot64_ss_},
    {"x86_float_bits64_integer_bits32_to_signed_truncate", 'g', 64, tot32_sd_},
    {"x86_float_bits64_integer_bits64_to_signed_truncate", 'g', 64, tot64_sd_},
    {"x86_float_bits32_compare_unordered", 'f', 32, ucomi_ss_},
    {"x86_float_bits64_compare_unordered", 'f', 64, ucomi_sd_},
    {"x86_float_bits32_compare_ordered", 'f', 32, comi_ss_},
    {"x86_float_bits64_compare_ordered", 'f', 64, comi_sd_},
};
const int reference_count = (int)(sizeof reference_rows / sizeof reference_rows[0]);

/* The run under `csr`; returns MXCSR after it. */
SHARED unsigned reference_run(int row, const void *a, const void *b, void *out, unsigned csr) {
    unsigned saved = _mm_getcsr(), after;
    volatile Run run = reference_rows[row].run;
    _mm_setcsr(csr);
    run((const float *)a, (const float *)b, (float *)out);
    after = _mm_getcsr();
    _mm_setcsr(saved);
    return after;
}
