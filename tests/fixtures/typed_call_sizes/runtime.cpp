// Stands for the C runtime in sizes.dll: compiled without types, as the
// runtime's own objects are for a program's PDB.
extern "C" double sin(double);
extern "C" float sinf(float);
#pragma function(sin, sinf)
extern "C" double sin(double x) { return x - x * x * x / 6; }
extern "C" float sinf(float x) { return x - x * x * x / 6; }
