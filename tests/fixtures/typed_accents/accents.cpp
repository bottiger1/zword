// Names that begin, end and consist of letters outside ASCII: a parameter, a
// local, a member, a type, an enumerator, a global and a called function.
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#define NI __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define EX extern "C" __attribute__((visibility("default"), noipa))
#define NI __attribute__((noipa))
#endif

struct Größé {
    int é;
    int ßa;
    int aß;
    long long 名;
    Größé *nächsté;
    virtual int ö(int x);
    virtual int fé(int é, int ß);
};
struct Ä { int ü; int ñ[4]; };
enum Ö { É, Aé, éA = 7 };
struct Sorté { Ö ö; Ä ä; bool ê; };

int volatile ï;
Ä ää[4];

NI int Größé::ö(int x) { return x + ï; }
NI int Größé::fé(int é, int ß) { return é * ß + ï; }
NI int zähle(Ä *ä, int k) { return ä->ü + k + ï; }
NI int é(Größé *ß) { return ß->é - ï; }
NI Ä *holé(int k) { return ää + k; }

// A parameter and a member that only are such a letter.
EX int f0(Ä *ä) { return ä->ü * 3 + ä->ñ[2]; }
// Three members of one object, and truth values of them.
EX int f1(Größé *ß, int é) {
    if (ß->ßa > é && ß->aß)
        return 4;
    return ß->名 != 0;
}
// A list, walked by a local.
EX int f2(Größé *é, int kß) {
    int ü = 0;
    while (é && é->é != kß) {
        ü += é->aß;
        é = é->nächsté;
    }
    return ü;
}
// Called functions, one named by a letter alone.
EX int f3(Größé *ß, Ä *ä, int éa) { return zähle(ä, éa) + é(ß) * 5; }
// Virtual calls.
EX int f4(Größé *aé) { return aé->fé(aé->é, aé->ßa) + aé->ö(aé->aß); }
// An enumerator, a member's member and a bool.
EX int f5(Sorté *é) { return é->ö == éA ? é->ä.ü : (é->ê ? é->ä.ñ[1] : 2); }
// An object of the function.
EX int f6(int é) {
    Ä ä;
    ä.ü = é;
    ä.ñ[0] = é * 3;
    return zähle(&ä, 1) + ä.ü;
}
// A result's member, and the global itself.
EX int f7(int ß) { return holé(ß)->ü + ää[1].ñ[3]; }
