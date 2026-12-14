.text
.p2align 5
.Lpack_order:
    .long 0, 1, 2, 4, 5, 6, 3, 7
.Lpack_bgra:
    .byte 2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, 128, 128, 128, 128
.Lpack_rgba:
    .byte 0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, 128, 128, 128, 128

# 16픽셀(64바이트)의 알파를 빼고 RGB 48바이트를 남긴다.
.p2align 4
.globl oc_pack_rgb
oc_pack_rgb:
    vbroadcasti128 ymm4, xmmword ptr [rip + .Lpack_bgra]
    test r9d, r9d
    jnz .Lpack_ready
    vbroadcasti128 ymm4, xmmword ptr [rip + .Lpack_rgba]
.Lpack_ready:
    vmovdqa ymm5, [rip + .Lpack_order]
.Lpack_next:
    vmovdqu ymm0, [rcx]
    vmovdqu ymm1, [rcx + 32]
    vpshufb ymm0, ymm0, ymm4
    vpshufb ymm1, ymm1, ymm4
    vpermd ymm0, ymm5, ymm0
    vpermd ymm1, ymm5, ymm1
    # 24바이트씩 모은 두 덩어리를 붙인다. 첫 번째의 빈 8바이트만 겹쳐 쓴다.
    vmovdqu [rdx], ymm0
    vmovdqu [rdx + 24], xmm1
    vextracti128 xmm2, ymm1, 1
    vmovq [rdx + 40], xmm2
    add rcx, 64
    add rdx, 48
    sub r8, 64
    jnz .Lpack_next
    vzeroupper
    ret

# BGRA에서 빨강·파랑을 바꾸고 알파를 255로 고쳐 직전 RGBA와 비교한다.
# 같은 줄은 메모리에 새로 쓰지 않는다.
.p2align 4
.Lscreen_swap:
    .byte 2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15
.globl oc_same_bgra
oc_same_bgra:
    vbroadcasti128 ymm4, xmmword ptr [rip + .Lscreen_swap]
    vpcmpeqd ymm5, ymm5, ymm5
    vpslld ymm5, ymm5, 24
    vpxor ymm3, ymm3, ymm3
.Lscreen_compare:
    .irp k, 0, 32, 64, 96
        vmovdqu ymm0, [rcx + \k]
        vpshufb ymm0, ymm0, ymm4
        vpor ymm0, ymm0, ymm5
        vpxor ymm0, ymm0, [rdx + \k]
        vpor ymm3, ymm3, ymm0
    .endr
    add rcx, 128
    add rdx, 128
    sub r8, 128
    jnz .Lscreen_compare
    xor eax, eax
    vptest ymm3, ymm3
    setz al
    vzeroupper
    ret
