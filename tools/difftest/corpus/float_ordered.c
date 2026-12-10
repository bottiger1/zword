/* Floating-point compares in an image with no parity test anywhere: every
 * compare here is one clang emits without checking for an unordered
 * result, so nothing in the image says NaN operands are handled. */
#include "t1corpus.h"

T1 _Bool fo_not_lt_not_gt(float a, float b) { return !(a < b) && !(a > b); }
T1 _Bool fo_not_lt_not_gt_d(double a, double b) { return !(a < b) && !(a > b); }
T1 int32_t fo_ge(double a, double b) { return a >= b; }
T1 int32_t fo_not_ge(double a, double b) { return !(a >= b); }
T1 int32_t fo_lt_select(float a, float b, int32_t x, int32_t y) { return a < b ? x : y; }
T1 int32_t fo_not_le_select(double a, double b, int32_t x, int32_t y) { return !(a <= b) ? x : y; }
T1 double fo_max(double a, double b) { return a > b ? a : b; }
T1 float fo_min(float a, float b) { return a < b ? a : b; }
