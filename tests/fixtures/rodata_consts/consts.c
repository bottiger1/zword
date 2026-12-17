/* Constants read from read-only image data, and data the loader or the
   function itself writes, which must not be read as constants. */

/* One constant read by four multiplications with stores between. */
__declspec(dllexport) void spread(float *out, const float *in)
{
    out[0] = in[0] * 1.25f;
    out[1] = in[1] * 1.25f;
    out[2] = in[2] * 1.25f;
    out[3] = in[3] * 1.25f;
}

/* One constant read on both sides of a call. */
__declspec(dllexport) double around(double x, double (*f)(double))
{
    double a = x * 0.375;
    double b = f(a);
    return b * 0.375 + a;
}

/* The import address table slot of malloc, read as a double: the loader
   writes the slot. */
extern double __imp_malloc;
__declspec(dllexport) double iat_bits(double x)
{
    return x * __imp_malloc + __imp_malloc;
}

/* A pointer table in read-only data, read as a double: a base relocation
   rewrites the slot. */
static const double first = 2.0, second = 3.0;
static const void *const table[2] = { &first, &second };
__declspec(dllexport) double table_bits(double x)
{
    return x * *(const volatile double *)&table[1];
}

/* A writable global. */
float scale = 1.5f;
__declspec(dllexport) void global_scale(float *out, const float *in)
{
    out[0] = in[0] * scale;
    out[1] = in[1] * scale;
}

/* A constant the function stores to before it reads it. */
static const float poked = 0.5f;
__declspec(dllexport) float poke(float x)
{
    *(volatile float *)&poked = x;
    return x * *(const volatile float *)&poked;
}
