// A unit that only declares them: which one `Pick<64>` means is unknown
// here, while `Solo` has one definition.
template <auto N> struct Pick;
struct Solo;
struct Holder {
    Pick<64u> *pick;
    Solo *solo;
};
extern "C" __attribute__((visibility("default"))) long declared(Pick<64u> *p) { return p != nullptr; }
extern "C" __attribute__((visibility("default"))) long solo(Solo *s) { return s == nullptr ? 7 : 3; }
extern "C" __attribute__((visibility("default"))) long hold(Holder *h) { return h->solo != nullptr; }
