.text
.p2align 5
.Lreverse_order:
    .long 7, 6, 5, 4, 3, 2, 1, 0

# 왼쪽에서 8픽셀씩 읽어 출력의 오른쪽 끝부터 채운다.
.p2align 4
.globl oc_reverse
oc_reverse:
    vmovdqa ymm0, [rip + .Lreverse_order]
.Lreverse_pixels:
    sub rdx, 32
    vpermd ymm1, ymm0, [rcx]
    vmovdqu [rdx], ymm1
    add rcx, 32
    sub r8, 32
    jnz .Lreverse_pixels
    vzeroupper
    ret

# 180° 돌린 화면. 16바이트 안의 순서와 빨강·파랑을 함께 바꾼 뒤 두 절반을 바꾼다.
.p2align 4
.Lreverse_bgra:
    .byte 14, 13, 12, 15, 10, 9, 8, 11, 6, 5, 4, 7, 2, 1, 0, 3
.globl oc_reverse_bgra
oc_reverse_bgra:
    vbroadcasti128 ymm0, xmmword ptr [rip + .Lreverse_bgra]
    vpcmpeqd ymm2, ymm2, ymm2
    vpslld ymm2, ymm2, 24
.Lreverse_screen:
    sub rdx, 32
    vmovdqu ymm1, [rcx]
    vpshufb ymm1, ymm1, ymm0
    vpermq ymm1, ymm1, 0x4e
    vpor ymm1, ymm1, ymm2
    vmovdqu [rdx], ymm1
    add rcx, 32
    sub r8, 32
    jnz .Lreverse_screen
    vzeroupper
    ret
