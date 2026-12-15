/* Pairs that change an immediate by one (a row) and also a memory operand's
   size, index or segment, RIP-relative and base-less operands included.
   Build with -DEDIT_new for the new build. */
#ifdef EDIT_new
#define V(old, new) #new
#else
#define V(old, new) #old
#endif
#define F(name, body) \
    __asm__(".text\n.globl " #name "\n.type " #name ",@function\n" #name ":\n" body "\n ret\n.size " #name ", .-" #name "\n");
static int v1 __attribute__((used));
F(h_ripsize, " add eax, " V(0x2005, 0x2006) "\n inc " V(dword, qword) " ptr [rip+v1]")
F(h_abs_index, " add eax, " V(0x3005, 0x3006) "\n mov eax, [" V(rcx, rdx) "*4+0x1000]")
F(h_seg, " add eax, " V(0x4005, 0x4006) "\n mov rax, " V(fs, gs) ":[rdi+8]")
F(h_size, " add eax, " V(0x7005, 0x7006) "\n inc " V(dword, qword) " ptr [rdi]")
