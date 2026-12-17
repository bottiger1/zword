/* Builds of a DLL (MSVC x64) whose read-only data holds text right
 * before the virtual table of a class whose objects the compiler
 * initializes as constants, so that only data takes the table's address:
 * compiled as two units, the text's first (TEXT_VT_TABLE unset), then
 * the table's (TEXT_VT_TABLE set), whose read-only data follows.
 *   EDIT_base:  the base build.
 *   EDIT_shift: tv_pad, read-only data before them, grows: the text and
 *               the table move. */
#ifndef TEXT_VT_TABLE
#ifdef EDIT_shift
#define PAD 64
#else
#define PAD 16
#endif
extern "C" __declspec(dllexport) const int tv_pad[PAD] = {2, 7, 1, 8};
extern "C" __declspec(dllexport) __declspec(noinline) const char *tv_name(void) {
    return "TvShape name";
}
#else
struct TvShape {
    int k;
    constexpr TvShape(int k) : k(k) {}
    virtual int area() const { return k * 3; }
    virtual int side() const { return k + 1; }
};
__declspec(dllexport) TvShape tv_shape(4);
extern "C" __declspec(dllexport) __declspec(noinline) int tv_area(const TvShape *s) {
    return s->area();
}
#endif
