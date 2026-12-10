/* Floating-point comparisons: every predicate, its negation, the
 * unordered forms, comparisons with constants, results used as values and
 * as branch conditions, and selects. NaN, signed zeros and infinities
 * separate the forms (inputs come from the harness's edge lists). */
#include "t1corpus.h"

T1 int32_t fc_eq_f(float a, float b) { return a == b; }
T1 int32_t fc_ne_f(float a, float b) { return a != b; }
T1 int32_t fc_lt_f(float a, float b) { return a < b; }
T1 int32_t fc_le_f(float a, float b) { return a <= b; }
T1 int32_t fc_gt_f(float a, float b) { return a > b; }
T1 int32_t fc_ge_f(float a, float b) { return a >= b; }
T1 int32_t fc_eq_d(double a, double b) { return a == b; }
T1 int32_t fc_ne_d(double a, double b) { return a != b; }
T1 int32_t fc_lt_d(double a, double b) { return a < b; }
T1 int32_t fc_le_d(double a, double b) { return a <= b; }
T1 int32_t fc_gt_d(double a, double b) { return a > b; }
T1 int32_t fc_ge_d(double a, double b) { return a >= b; }

/* Negated predicates: true for unordered operands. */
T1 int32_t fc_nlt_f(float a, float b) { return !(a < b); }
T1 int32_t fc_nle_f(float a, float b) { return !(a <= b); }
T1 int32_t fc_ngt_d(double a, double b) { return !(a > b); }
T1 int32_t fc_nge_d(double a, double b) { return !(a >= b); }
/* `ucomiss; sete` without a parity test at -O2. */
T1 int32_t fc_not_less_not_greater_f(float a, float b) { return !(a < b) && !(a > b); }
T1 int32_t fc_not_less_not_greater_d(double a, double b) { return !(a < b) && !(a > b); }
T1 int32_t fc_less_or_greater_d(double a, double b) { return a < b || a > b; }
T1 int32_t fc_unordered_d(double a, double b) { return a != a || b != b; }
T1 int32_t fc_ordered_f(float a, float b) { return a == a && b == b; }
T1 int32_t fc_self_ne_d(double a) { return a != a; }
T1 int32_t fc_self_eq_f(float a) { return a == a; }

/* Against constants: zero (and -0.0 equal to it), one, an infinity. */
T1 int32_t fc_eq_zero_d(double a) { return a == 0.0; }
T1 int32_t fc_ne_zero_f(float a) { return a != 0.0f; }
T1 int32_t fc_gt_zero_d(double a) { return a > 0.0; }
T1 int32_t fc_lt_zero_f(float a) { return a < 0.0f; }
T1 int32_t fc_le_one_d(double a) { return a <= 1.0; }
T1 int32_t fc_ge_half_f(float a) { return a >= 0.5f; }
T1 int32_t fc_eq_inf_d(double a) { return a == __builtin_inf(); }
T1 int32_t fc_lt_big_f(float a) { return a < 3.0e38f; }

/* As branch conditions, with distinct results per path. */
T1 int32_t fc_branch3_d(double a, double b) {
    if (a < b) return 1;
    if (a > b) return 2;
    if (a == b) return 3;
    return 4;
}
T1 int32_t fc_branch3_f(float a, float b) {
    if (a <= b) return 10;
    if (a >= b) return 20;
    return 30;
}
T1 int32_t fc_branch_eq_d(double a, double b) {
    if (a == b) return 7;
    return 9;
}
T1 int32_t fc_branch_ne_f(float a, float b) {
    if (a != b) return 5;
    return 6;
}
T1 int32_t fc_and_d(double a, double b, double c) { return a < b && b < c; }
T1 int32_t fc_or_f(float a, float b, float c) { return a > b || b > c; }
T1 int32_t fc_mixed_int(double a, int32_t k) {
    if (a > 1.0 && k > 3) return 1;
    if (a < -1.0 || k < -3) return 2;
    return 3;
}

/* Selects. */
T1 double fc_min_d(double a, double b) { return a < b ? a : b; }
T1 double fc_max_d(double a, double b) { return a > b ? a : b; }
T1 float fc_min_f(float a, float b) { return a < b ? a : b; }
T1 float fc_max_f(float a, float b) { return a > b ? a : b; }
T1 float fc_min_rev_f(float a, float b) { return b < a ? b : a; }
T1 double fc_clamp_d(double a) { return a < -1.0 ? -1.0 : a > 1.0 ? 1.0 : a; }
T1 float fc_clamp01_f(float a) { return a > 0.0f ? (a < 1.0f ? a : 1.0f) : 0.0f; }
T1 int32_t fc_select_int_d(double a, double b, int32_t x, int32_t y) { return a <= b ? x : y; }
T1 double fc_select_ne_d(double a, double b) { return a != b ? a - b : 1.0; }
T1 int64_t fc_count_lt(double a, double b, double c, double d) {
    return (int64_t)(a < b) + (int64_t)(b < c) + (int64_t)(c < d) + (int64_t)(d < a);
}
T1 uint32_t fc_bits_of_compares(float a, float b) {
    return (uint32_t)(a < b) | (uint32_t)(a <= b) << 1 | (uint32_t)(a == b) << 2 | (uint32_t)(a != b) << 3 |
           (uint32_t)(a >= b) << 4 | (uint32_t)(a > b) << 5;
}
