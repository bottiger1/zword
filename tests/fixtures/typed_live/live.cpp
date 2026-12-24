// Built with /O2.
// The call of `create` finds R9 set by other code: the text lists one
// argument more than the prototype has, after a `float` it knows.
extern "C" int _fltused = 0;
struct Filter { int first, count; };
struct Engine {
    virtual void unused() = 0;
    virtual void send(Filter &filter, float delay, const void *data, int size) = 0;
};
Engine *engine;
struct Effect {
    virtual int size();
    int width, height;
    void create(Filter &filter, float delay);
};
__declspec(noinline) int Effect::size() { return height; }
Effect effect;
__declspec(noinline) void Effect::create(Filter &filter, float delay) {
    engine->send(filter, delay, this, size());
}
extern "C" __declspec(dllexport) void show(Filter &filter, float delay, int height, int width) {
    width = (width & 4095) | 4096;
    if (effect.width != width) effect.width = width;
    if (effect.height != height) effect.height = height;
    effect.create(filter, delay);
}
