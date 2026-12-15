# Non-variadic System V functions that branch on AL before storing an
# XMM argument. Built by build.sh into notva.so. Never run.
.intel_syntax noprefix
.text
# A float setter: AL from `setp` of its own comparison, then
# `test al, al` guards the store of XMM0.
.globl setp_flag
.type setp_flag, @function
setp_flag:
  movss xmm1, DWORD PTR [rdi+4]
  ucomiss xmm1, xmm1
  mov edx, 1
  setp al
  cmovne eax, edx
  test al, al
  jne 1f
  ret
1: movss DWORD PTR [rdi+4], xmm0
  ret
.size setp_flag, .-setp_flag
# A flag in entry AL guarding one store of XMM0 through a pointer.
.globl al_flag
.type al_flag, @function
al_flag:
  test al, al
  je 1f
  movsd [rdi], xmm0
1: ret
.size al_flag, .-al_flag
# EAX compared with a count.
.globl eax_count
.type eax_count, @function
eax_count:
  cmp eax, 3
  jne 1f
  movsd [rdi], xmm0
1: ret
.size eax_count, .-eax_count
.section .note.GNU-stack,"",@progbits
