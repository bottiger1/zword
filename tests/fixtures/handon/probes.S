/* Review probes (asm): e2 hands the address of the slot it pushed RSI to
   on to g_ptr2, which reads RSI through it; k_13 reads RDI and RDX, k_2
   only RSI. Each c_* caller sets RDI and leaves RSI and RDX untouched. */
.intel_syntax noprefix
.text
.globl g_ptr2
.type g_ptr2, @function
g_ptr2:
 mov rax, [rdi]
 ret
.size g_ptr2, .-g_ptr2
.globl e2
.type e2, @function
e2:
 push rbx
 mov rbx, [rdi]
 push rsi
 mov rdi, rsp
 call g_ptr2
 pop rsi
 add rax, rbx
 pop rbx
 ret
.size e2, .-e2
.globl c_e2
.type c_e2, @function
c_e2:
 add rdi, 1
 call e2
 add rax, 1
 ret
.size c_e2, .-c_e2
.intel_syntax noprefix
.text
.globl k_123
.type k_123, @function
k_123:
 lea rax, [rdi + rsi]
 add rax, rdx
 ret
.size k_123, .-k_123
.globl c_k_123
.type c_k_123, @function
c_k_123:
 add rdi, 1
 call k_123
 add rax, 1
 ret
.size c_k_123, .-c_k_123
.globl k_13
.type k_13, @function
k_13:
 lea rax, [rdi + rdx]
 ret
.size k_13, .-k_13
.globl c_k_13
.type c_k_13, @function
c_k_13:
 add rdi, 1
 call k_13
 add rax, 1
 ret
.size c_k_13, .-c_k_13
.globl k_2
.type k_2, @function
k_2:
 lea rax, [rsi + 1]
 ret
.size k_2, .-k_2
.globl c_k_2
.type c_k_2, @function
c_k_2:
 add rdi, 1
 call k_2
 add rax, 1
 ret
.size c_k_2, .-c_k_2
# Review round 2: e4 pushes RDX and RSI and passes the lower slot's
# address; g_ptr3 reads both words. e5 passes a scratch slot below RDX.
.intel_syntax noprefix
.text
.globl g_ptr3
.type g_ptr3, @function
g_ptr3:
 mov rax, [rdi]
 add rax, [rdi+8]
 ret
.size g_ptr3, .-g_ptr3
# e4: push rdx; push rsi; rdi = rsp (&rsi slot); g reads rsi and rdx through it.
.globl e4
.type e4, @function
e4:
 push rbx
 mov rbx, [rdi]
 push rdx
 push rsi
 mov rdi, rsp
 call g_ptr3
 pop rsi
 pop rdx
 add rax, rbx
 pop rbx
 ret
.size e4, .-e4
.globl c_e4
.type c_e4, @function
c_e4:
 add rdi, 1
 call e4
 add rax, 1
 ret
.size c_e4, .-c_e4
# e5: the slot address escapes through a lea with an offset below the slot (rdi = rsp - 8 + 8 via a base 8 lower).
.globl e5
.type e5, @function
e5:
 push rbx
 mov rbx, [rdi]
 push rdx
 sub rsp, 8
 mov rdi, rsp
 mov qword ptr [rsp], 7
 call g_ptr3
 add rsp, 8
 pop rdx
 add rax, rbx
 pop rbx
 ret
.size e5, .-e5
.globl c_e5
.type c_e5, @function
c_e5:
 add rdi, 1
 call e5
 add rax, 1
 ret
.size c_e5, .-c_e5

# Review round 3 probes (e6.S): e6 hands out the CFA above a pushed RSI;
# e7 and e8 put a pad or a pushed immediate between two pushes; e9
# overwrites a save; e10 stores RSP; e11 passes it by lea.
.macro FN name
.globl \name
.type \name, @function
\name:
.endm
.macro CALLER name callee
FN \name
 add rdi, 1
 call \callee
 add rax, 1
 ret
.endm
# g_up(p): reads p[-2] (a slot below the pointer, as code given a CFA reads a save through CFI).
FN g_up
 mov rax, [rdi-16]
 ret
# g_three6(p): reads p[0], p[1], p[2].
FN g_three6
 mov rax, [rdi]
 add rax, [rdi+8]
 add rax, [rdi+16]
 ret
# e6: push rsi; hand out the CFA (entry rsp + 8); g_up reads the pushed RSI through it.
FN e6
 push rsi
 lea rdi, [rsp+16]
 call g_up
 pop rsi
 ret
CALLER c_e6 e6
# e7: push rdx; sub rsp, 8 (a pad); push rsi; rdi = rsp; g_three6 reads rsi, the pad and rdx.
FN e7
 push rdx
 sub rsp, 8
 push rsi
 mov rdi, rsp
 call g_three6
 pop rsi
 add rsp, 8
 pop rdx
 ret
CALLER c_e7 e7
# e8: push rdx; push 0; push rsi; rdi = rsp; g_three6 reads rsi, 0 and rdx.
FN e8
 push rdx
 push 0
 push rsi
 mov rdi, rsp
 call g_three6
 pop rsi
 add rsp, 8
 pop rdx
 ret
CALLER c_e8 e8
# e9: push rdx; push rsi; the RSI slot overwritten with 5; rdi = rsp; g_three6 reads 5, rdx and the return address.
FN e9
 push rdx
 push rsi
 mov qword ptr [rsp], 5
 mov rdi, rsp
 call g_three6
 pop rsi
 pop rdx
 ret
CALLER c_e9 e9
# e10: push rsi; the stack pointer stored to memory at [rdi] (escape by store); g_ind reads it back.
FN g_ind
 mov rax, [rdi]
 mov rax, [rax]
 ret
FN e10
 push rsi
 mov [rdi], rsp
 call g_ind
 pop rsi
 ret
CALLER c_e10 e10
# e11: push rsi; lea rdi, [rsp+0] passed (lea form).
FN e11
 push rsi
 lea rdi, [rsp]
 call g_three6
 pop rsi
 ret
CALLER c_e11 e11

# Review round 4 probes (e12.S): e12 pushes a computed value inside the block;
# e13 writes the pad with the result after the call; e14 stores EDI into it.
# e12: push rdx; push a computed value; push rsi; rdi = rsp: a three-word block built by pushes; g reads all three.
FN e12
 push rdx
 lea rax, [rdi+1]
 push rax
 push rsi
 mov rdi, rsp
 call g_three6
 pop rsi
 add rsp, 8
 pop rdx
 ret
CALLER c_e12 e12
# e13: push rdx; pad; push rsi; rdi = rsp; call; the pad written with the result only after the call.
FN e13
 push rdx
 sub rsp, 8
 push rsi
 mov rdi, rsp
 call g_three6
 mov [rsp+8], rax
 pop rsi
 add rsp, 8
 pop rdx
 ret
CALLER c_e13 e13
# e14: push rdx; push rsi; push the entry RDI half-written (a 32-bit store into the gap); rdi = base.
FN e14
 push rdx
 sub rsp, 8
 mov dword ptr [rsp], edi
 push rsi
 mov rdi, rsp
 call g_three6
 pop rsi
 add rsp, 8
 pop rdx
 ret
CALLER c_e14 e14

# Review round 5 probes (e15.S): e15 copies RSP through RAX; e16 passes the slot
# below the save; e17 pushes RSI as the callee's stack argument; e18 tests the
# flags of `sub rsp, 8`.
FN g_one15
 mov rax, [rdi]
 ret
# e15: RSP copied to RAX, then to RDI, then passed.
FN e15
 push rsi
 mov rax, rsp
 mov rdi, rax
 call g_one15
 pop rsi
 ret
CALLER c_e15 e15
# e16: sub rsp, 8 then mov rdi, rsp (the slot below the save), g reads [rdi+8].
FN g_up8
 mov rax, [rdi+8]
 ret
FN e16
 push rsi
 sub rsp, 8
 mov rdi, rsp
 call g_up8
 add rsp, 8
 pop rsi
 ret
CALLER c_e16 e16
# e17: the pushed RSI is the callee's stack argument (RSP carried as itself); g7 reads [rsp+8].
FN g7
 mov rax, [rsp+8]
 ret
FN e17
 push rsi
 call g7
 pop rsi
 ret
CALLER c_e17 e17
# e18: RSP passed in RDI by `lea rdi, [rsp+8]` after a `sub rsp, 8` whose flags are tested.
FN e18
 push rsi
 sub rsp, 8
 jz 1f
 lea rdi, [rsp+8]
 call g_one15
1:
 add rsp, 8
 pop rsi
 ret
CALLER c_e18 e18
