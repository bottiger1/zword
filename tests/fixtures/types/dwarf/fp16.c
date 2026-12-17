/* Float parameters after SSE-class scalars that are not float or double
 * (System V x86-64). Synthetic names only. */
struct v2 {
    float x, y;
};

__attribute__((noinline)) void h16_pair(_Float16 h, float a, float b, struct v2 *o)
{
    o->x = a - b;
    o->y = b;
}

__attribute__((noinline)) double h16_sub(_Float16 h, double x, double y)
{
    return x - y;
}

__attribute__((noinline)) double cfi_sub(float _Complex c, long n, double x)
{
    return x - (double)n;
}
