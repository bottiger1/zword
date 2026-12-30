// Stands for the C runtime: compiled without types, as its own objects are
// for a program's debug information.
extern "C" double sin(double);
extern "C" double cos(double);
extern "C" float sinf(float);
#ifdef _MSC_VER
#pragma function(sin, cos, sinf)
#endif
extern "C" double sin(double x) { return x - x * x * x / 6; }
extern "C" double cos(double x) { return 1 - x * x / 2; }
extern "C" float sinf(float x) { return x - x * x * x / 6; }
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
