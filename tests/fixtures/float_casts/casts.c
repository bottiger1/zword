/* Conversions from floating point to int whose readers take the integer
   as signed, compiled for the float_casts fixture (see README.md). */

int below_int(float f, int b) { return (int)f < b; }

/* The empty asm keeps the integer in a general register, so the
   conversions stay scalar (CVTTSS2SI, CVTSI2SS). */
float whole(float f) {
    int i = (int)f;
    __asm__("" : "+r"(i));
    return (float)i;
}

int halve(double d, int n) { return (int)d / n; }

long widen(float f) { return (long)(int)f; }

__attribute__((noinline, visibility("hidden"))) long twice(long x) { return x * 2 + 1; }

long pass_int(float f) { return twice((unsigned)(int)f) + 3; }

void call_int(void (*fn)(int), float f) { fn((int)f); }

int entry(void) { return 0; }
