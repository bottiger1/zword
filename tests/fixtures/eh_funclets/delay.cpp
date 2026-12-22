// A delay-loaded import: the linker's tail merge ends in a register jump
// after the range its exception-directory row declares.
extern "C" __declspec(dllimport) int __stdcall MessageBeep(unsigned type);

extern "C" __declspec(dllexport) int beep(unsigned type) { return MessageBeep(type) + 1; }
