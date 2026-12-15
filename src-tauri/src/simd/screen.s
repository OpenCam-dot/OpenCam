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

# 돋보기에서 각 픽셀을 세 번씩 쓴다.
.p2align 5
.Llens_order:
    .long 0, 0, 0, 1, 1, 1, 2, 2
    .long 2, 3, 3, 3, 4, 4, 4, 5
    .long 5, 5, 6, 6, 6, 7, 7, 7
.globl oc_lens
oc_lens:
    vmovdqa ymm2, [rip + .Llens_order]
    vmovdqa ymm3, [rip + .Llens_order + 32]
    vmovdqa ymm4, [rip + .Llens_order + 64]
    vpcmpeqd ymm5, ymm5, ymm5
    vpslld ymm5, ymm5, 24
.Llens:
    vpor ymm0, ymm5, [rcx]
    vpermd ymm1, ymm2, ymm0
    vmovdqu [rdx], ymm1
    vpermd ymm1, ymm3, ymm0
    vmovdqu [rdx + 32], ymm1
    vpermd ymm1, ymm4, ymm0
    vmovdqu [rdx + 64], ymm1
    add rcx, 32
    add rdx, 96
    sub r8, 32
    jnz .Llens
    vzeroupper
    ret

# 가로로 이어진 2·3·4칸의 가운데 색을 여덟 개씩 남긴다.
.p2align 5
.Lreduce_a:
    .long 1, 4, 7, 0, 0, 0, 0, 0
.Lreduce_b:
    .long 0, 0, 0, 2, 5, 0, 0, 0
.Lreduce_c:
    .long 0, 0, 0, 0, 0, 0, 3, 6
.Lreduce_d:
    .long 0, 4, 1, 5, 2, 6, 3, 7
.globl oc_reduce
oc_reduce:
    cmp r9, 4
    je .Lreduce_four
    cmp r9, 2
    je .Lreduce_two
    vmovdqa ymm3, [rip + .Lreduce_a]
    vmovdqa ymm4, [rip + .Lreduce_b]
    vmovdqa ymm5, [rip + .Lreduce_c]
# 24칸에서 1, 4, 7, 10, 13, 16, 19, 22번 칸을 고른다.
.Lreduce_three_loop:
    vpermd ymm0, ymm3, [rcx]
    vpermd ymm1, ymm4, [rcx + 32]
    vpermd ymm2, ymm5, [rcx + 64]
    vpblendd ymm0, ymm0, ymm1, 0x18
    vpblendd ymm0, ymm0, ymm2, 0xe0
    vmovdqu [rdx], ymm0
    add rcx, 96
    add rdx, 32
    sub r8, 32
    jnz .Lreduce_three_loop
    vzeroupper
    ret
.Lreduce_four:
    vmovdqa ymm3, [rip + .Lreduce_d]
# 네 칸마다 세 번째 색을 고른 뒤 왼쪽부터 차례로 놓는다.
.Lreduce_four_loop:
    vmovups ymm0, [rcx]
    vmovups ymm1, [rcx + 64]
    vshufps ymm0, ymm0, [rcx + 32], 0xaa
    vshufps ymm1, ymm1, [rcx + 96], 0xaa
    vshufps ymm0, ymm0, ymm1, 0x88
    vpermd ymm0, ymm3, ymm0
    vmovdqu [rdx], ymm0
    add rcx, 128
    add rdx, 32
    sub r8, 32
    jnz .Lreduce_four_loop
    vzeroupper
    ret
.Lreduce_two:
    vmovups ymm0, [rcx]
    vshufps ymm0, ymm0, [rcx + 32], 0xdd
    vpermq ymm0, ymm0, 0xd8
    vmovdqu [rdx], ymm0
    add rcx, 64
    add rdx, 32
    sub r8, 32
    jnz .Lreduce_two
    vzeroupper
    ret

# MP4 전용 녹화의 현재 화면과 커서에 쓸 알파를 복원한다. 16픽셀에 필요한 48바이트만 읽는다.
.p2align 4
.Lunpack_rgba:
    .byte 0, 1, 2, 128, 3, 4, 5, 128, 6, 7, 8, 128, 9, 10, 11, 128
.Lunpack_bgra:
    .byte 2, 1, 0, 128, 5, 4, 3, 128, 8, 7, 6, 128, 11, 10, 9, 128
.globl oc_unpack_rgb
oc_unpack_rgb:
    vbroadcasti128 ymm4, xmmword ptr [rip + .Lunpack_bgra]
    test r9d, r9d
    jnz .Lunpack_ready
    vbroadcasti128 ymm4, xmmword ptr [rip + .Lunpack_rgba]
.Lunpack_ready:
    vpcmpeqd ymm5, ymm5, ymm5
    vpslld ymm5, ymm5, 24
.Lunpack_next:
    vmovdqu xmm0, [rcx]
    vmovdqu xmm1, [rcx + 16]
    vmovdqu xmm2, [rcx + 32]
    vpalignr xmm3, xmm1, xmm0, 12
    vinserti128 ymm0, ymm0, xmm3, 1
    vpalignr xmm1, xmm2, xmm1, 8
    vpsrldq xmm2, xmm2, 4
    vinserti128 ymm1, ymm1, xmm2, 1
    vpshufb ymm0, ymm0, ymm4
    vpshufb ymm1, ymm1, ymm4
    vpor ymm0, ymm0, ymm5
    vpor ymm1, ymm1, ymm5
    vmovdqu [rdx], ymm0
    vmovdqu [rdx + 32], ymm1
    add rcx, 48
    add rdx, 64
    sub r8, 48
    jnz .Lunpack_next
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
