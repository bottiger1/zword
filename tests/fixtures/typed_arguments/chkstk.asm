; The stack probe a function with a frame of a computed size calls: RAX bytes
; below the caller's stack pointer are touched, one page after another.
_TEXT SEGMENT
PUBLIC __chkstk
__chkstk PROC
    sub     rsp, 10h
    mov     [rsp], r10
    mov     [rsp+8], r11
    xor     r11, r11
    lea     r10, [rsp+18h]
    sub     r10, rax
    cmovb   r10, r11
    mov     r11, gs:[10h]
    cmp     r10, r11
    jae     done
    and     r10w, 0F000h
next:
    lea     r11, [r11-1000h]
    mov     byte ptr [r11], 0
    cmp     r10, r11
    jne     next
done:
    mov     r10, [rsp]
    mov     r11, [rsp+8]
    add     rsp, 10h
    ret
__chkstk ENDP
_TEXT ENDS
END
