/* `after_double` ends without the `long` it declares: what it computed last is
 * in XMM0, where a `double` is returned, and RAX is what the caller left.
 * `twice` computes the same and returns it. */
#define EXPORT __attribute__((visibility("default")))

volatile double fraction;

EXPORT long after_double(double x) {
    fraction = x * 2;
}

EXPORT double twice(double x) {
    double y = x * 2;
    fraction = y;
    return y;
}
