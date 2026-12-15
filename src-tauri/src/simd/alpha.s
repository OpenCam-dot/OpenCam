# 알파를 계산할 때는 4픽셀의 RGBA를 각각 16비트로 늘려 한꺼번에 처리한다.
# 0 <= x <= 65025 + 127에서 x / 255의 몫은 (x + 1) * 257의 상위 16비트다.
.text
.p2align 5
.Lalpha_255:
    .fill 8, 4, 0xff000000
.Lalpha_words:
    .quad 0x00ff000000000000, 0x00ff000000000000, 0x00ff000000000000, 0x00ff000000000000
.Lalpha_div:
    .fill 16, 2, 257
.Lalpha_round:
    .fill 16, 2, 128
.Lalpha_add:
    .fill 16, 2, 1
.Lalpha_strip:
    .byte 0,1,2,4,5,6,8,9,10,12,13,14,128,128,128,128
.p2align 5
# 1/255 = 1/256 + 1/65280. 8비트 알파 256개에서 나눈 값과 비트까지 같다.
.Lalpha_256:
    .fill 8, 4, 0x3b800000
.Lalpha_delta:
    .fill 8, 4, 0x37808081
.Lalpha_scale:
    .fill 8, 4, 0x437f0000
.Lalpha_one:
    .fill 8, 4, 0x3f800000
.Lalpha_half:
    .fill 8, 4, 0x3f000000

# 두 출력 칸에 필요한 왼쪽 또는 오른쪽 색을 가져온다. 색을 섞기 전에 투명도를 곱한다.
.macro oc_scale_sample reg, low, pos
    mov eax, [rdx + \pos]
    mov r10d, [rdx + 12 + \pos]
    vmovd \low, [rcx + rax * 4]
    vpinsrd \low, \low, [rcx + r10 * 4], 1
    vpmovzxbd \reg, \low
    vcvtdq2ps \reg, \reg
    vpermilps ymm2, \reg, 255
    vmulps ymm3, ymm2, [rip + .Lalpha_delta]
    vmulps ymm2, ymm2, ymm4
    vaddps ymm2, ymm2, ymm3
    vblendps \reg, \reg, ymm5, 0x88
    vmulps \reg, \reg, ymm2
.endm
.p2align 4
.globl oc_scale_line
oc_scale_line:
    vmovaps ymm4, [rip + .Lalpha_256]
    vmovaps ymm5, [rip + .Lalpha_one]
.Lscale_line:
    oc_scale_sample ymm0, xmm0, 0
    oc_scale_sample ymm1, xmm1, 4
    vbroadcastss ymm2, [rdx + 8]
    vbroadcastss ymm3, [rdx + 20]
    vblendps ymm2, ymm2, ymm3, 0xf0
    vsubps ymm1, ymm1, ymm0
    vmulps ymm1, ymm1, ymm2
    vaddps ymm0, ymm0, ymm1
    vpsrad ymm2, ymm2, 31
    vandnps ymm0, ymm2, ymm0
    vmovups [r8], ymm0
    add rdx, 24
    add r8, 32
    sub r9, 2
    jnz .Lscale_line
    vzeroupper
    ret
.purgem oc_scale_sample

# RCX의 32바이트 묶음 중 알파가 255가 아닌 픽셀이 하나라도 있는지 확인한다.
.p2align 4
.globl oc_has_alpha
oc_has_alpha:
    vmovdqa ymm1, [rip + .Lalpha_255]
    mov eax, 1
.Lalpha_check:
    vmovdqu ymm0, [rcx]
    vptest ymm0, ymm1
    jnc .Lalpha_end
    add rcx, 32
    sub rdx, 32
    jnz .Lalpha_check
    xor eax, eax
.Lalpha_end:
    vzeroupper
    ret

# 흐리기 전 색상에 불투명도를 곱한다. 127을 더해 반올림하며 알파 자체는 그대로 둔다.
.p2align 4
.globl oc_premultiply
oc_premultiply:
    vmovdqa ymm2, [rip + .Lalpha_words]
    vmovdqa ymm3, [rip + .Lalpha_round]
    vmovdqa ymm4, [rip + .Lalpha_div]
.Lpremul:
    vpmovzxbw ymm0, xmmword ptr [rcx]
    vpshuflw ymm1, ymm0, 255
    vpshufhw ymm1, ymm1, 255
    vpor ymm0, ymm0, ymm2
    vpmullw ymm0, ymm0, ymm1
    vpaddw ymm0, ymm0, ymm3
    vpmulhuw ymm0, ymm0, ymm4
    vextracti128 xmm1, ymm0, 1
    vpackuswb xmm0, xmm0, xmm1
    vmovdqu [rcx], xmm0
    add rcx, 16
    sub rdx, 16
    jnz .Lpremul
    vzeroupper
    ret

# RCX는 앞 그림, RDX는 바탕 겸 출력. R8은 두 줄의 길이(16의 배수).
# R9D는 나누기 전에 더할 값이다. 콜라주는 0, 그리기·삽입은 127이다.
# 알파에 대해서는 앞 그림의 색을 255로 두어 a + 바탕 알파 * (255 - a) / 255를 얻는다.
.p2align 4
.globl oc_over
oc_over:
    inc r9d
    vmovd xmm4, r9d
    vpbroadcastw ymm4, xmm4
    vmovdqa ymm5, [rip + .Lalpha_div]
.Lover:
    vpmovzxbw ymm0, xmmword ptr [rcx]
    vpshuflw ymm1, ymm0, 255
    vpshufhw ymm1, ymm1, 255
    vpor ymm0, ymm0, [rip + .Lalpha_words]
    vpmovzxbw ymm2, xmmword ptr [rdx]
    vpsubw ymm0, ymm0, ymm2
    vpmullw ymm0, ymm0, ymm1
    vpsllw ymm3, ymm2, 8
    vpsubw ymm3, ymm3, ymm2
    vpaddw ymm0, ymm0, ymm3
    vpaddw ymm0, ymm0, ymm4
    vpmulhuw ymm0, ymm0, ymm5
    vextracti128 xmm1, ymm0, 1
    vpackuswb xmm0, xmm0, xmm1
    vmovdqu [rdx], xmm0
    add rcx, 16
    add rdx, 16
    sub r8, 16
    jnz .Lover
    vzeroupper
    ret

# 페이드와 확대가 공유하는 마지막 단계. YMM0은 알파를 곱한 색, YMM1은 픽셀 알파,
# YMM3은 그림 전체 불투명도다. 두 픽셀을 합성한 뒤 한 번만 반올림한다.
.macro oc_composite_pair
    vmulps ymm0, ymm0, ymm3
    vmulps ymm1, ymm1, ymm3
    vmulps ymm2, ymm1, ymm4
    vblendps ymm0, ymm0, ymm2, 0x88
    vsubps ymm1, ymm5, ymm1
    vpmovzxbd ymm2, qword ptr [rdx]
    vcvtdq2ps ymm2, ymm2
    vmulps ymm2, ymm2, ymm1
    vaddps ymm0, ymm0, ymm2
    # 0.5 바로 아래의 값도 버리도록 정수부를 뺀 뒤 비교한다.
    vcvttps2dq ymm1, ymm0
    vcvtdq2ps ymm2, ymm1
    vsubps ymm0, ymm0, ymm2
    vcmpps ymm0, ymm0, [rip + .Lalpha_half], 13
    vpsubd ymm1, ymm1, ymm0
    vextracti128 xmm2, ymm1, 1
    vpackssdw xmm1, xmm1, xmm2
    vpackuswb xmm1, xmm1, xmm1
    vmovq [rdx], xmm1
.endm

# RCX는 앞 그림, RDX는 바탕. R8은 8의 배수이고 XMM3은 그림 전체 불투명도다.
.p2align 4
.globl oc_overlay_fade
oc_overlay_fade:
    vbroadcastss ymm3, xmm3
    vmovaps ymm4, [rip + .Lalpha_scale]
    vmovaps ymm5, [rip + .Lalpha_one]
.Loverlay_fade:
    vpmovzxbd ymm0, qword ptr [rcx]
    vcvtdq2ps ymm0, ymm0
    vpermilps ymm1, ymm0, 255
    vdivps ymm1, ymm1, ymm4
    vmulps ymm0, ymm0, ymm1
    oc_composite_pair
    add rcx, 8
    add rdx, 8
    sub r8, 8
    jnz .Loverlay_fade
    vzeroupper
    ret

# 가로 보간을 마친 두 줄(RCX, R9)을 세로로 섞어 바탕(RDX)에 합성한다.
# 원본은 픽셀당 실수 4개, 출력은 픽셀당 4바이트다. R8은 출력 길이다.
.p2align 4
.globl oc_overlay_rows
oc_overlay_rows:
    vbroadcastss ymm3, dword ptr [rsp + 48]
    vmovaps ymm4, [rip + .Lalpha_scale]
    vmovaps ymm5, [rip + .Lalpha_one]
.Loverlay_rows:
    vmovups ymm1, [rcx]
    vmovups ymm0, [r9]
    vsubps ymm0, ymm0, ymm1
    vbroadcastss ymm2, dword ptr [rsp + 40]
    vmulps ymm0, ymm0, ymm2
    vaddps ymm0, ymm1, ymm0
    vpermilps ymm1, ymm0, 255
    oc_composite_pair
    add rcx, 32
    add r9, 32
    add rdx, 8
    sub r8, 8
    jnz .Loverlay_rows
    vzeroupper
    ret

# 회전할 때는 한 픽셀의 이웃 네 칸(16바이트)과 가로·세로 비율(8바이트)이 한 묶음이다.
# 두 묶음에서 같은 모서리의 RGB를 꺼내 실수로 늘리고 알파를 곱한다. 알파 자리에는 1을 쓴다.
.p2align 5
.irp pos,0,4,8,12
.Lcorner_\pos:
    .rept 2
        .long 0x80808000 + \pos, 0x80808001 + \pos, 0x80808002 + \pos, 0x80808080
    .endr
.endr
.macro oc_corner out, pos, alpha
    vpshufb \out, ymm0, [rip + .Lcorner_\pos]
    vcvtdq2ps \out, \out
    vblendps \out, \out, [rip + .Lalpha_one], 0x88
    vpermilps ymm5, ymm1, \alpha
    vmulps \out, \out, ymm5
.endm
.p2align 4
.globl oc_overlay_quads
oc_overlay_quads:
    vmovd r9d, xmm3
.Loverlay_quads:
    vmovdqu xmm0, [rcx]
    vinserti128 ymm0, ymm0, [rcx + 24], 1
    vpsrld ymm1, ymm0, 24
    vcvtdq2ps ymm1, ymm1
    vdivps ymm1, ymm1, [rip + .Lalpha_scale]
    oc_corner ymm2, 0, 0
    oc_corner ymm3, 4, 0x55
    vmovq xmm4, [rcx + 16]
    vmovq xmm5, [rcx + 40]
    vinsertf128 ymm4, ymm4, xmm5, 1
    # 위쪽 두 칸, 아래쪽 두 칸을 가로로 섞은 뒤 세로로 섞는다.
    vpermilps ymm5, ymm4, 0
    vsubps ymm3, ymm3, ymm2
    vmulps ymm3, ymm3, ymm5
    vaddps ymm2, ymm2, ymm3
    oc_corner ymm3, 8, 0xaa
    oc_corner ymm0, 12, 0xff
    vpermilps ymm5, ymm4, 0
    vsubps ymm0, ymm0, ymm3
    vmulps ymm0, ymm0, ymm5
    vaddps ymm0, ymm3, ymm0
    vpermilps ymm5, ymm4, 0x55
    vsubps ymm0, ymm0, ymm2
    vmulps ymm0, ymm0, ymm5
    vaddps ymm0, ymm2, ymm0
    vpermilps ymm1, ymm0, 255
    vmovd xmm3, r9d
    vbroadcastss ymm3, xmm3
    vmovaps ymm4, [rip + .Lalpha_scale]
    vmovaps ymm5, [rip + .Lalpha_one]
    oc_composite_pair
    add rcx, 48
    add rdx, 8
    sub r8, 8
    jnz .Loverlay_quads
    vzeroupper
    ret
.purgem oc_corner
.purgem oc_composite_pair

# MP4는 같은 버퍼에 RGBA를 쓴다. JPEG·BMP는 알파를 빼고 별도 버퍼에 12바이트만 쓴다.
.p2align 4
.globl oc_flatten
oc_flatten:
    xor r10d, r10d
    jmp .Lflatten_setup
.p2align 4
.globl oc_rgb
oc_rgb:
    mov r10d, 1
.Lflatten_setup:
    vmovd xmm2, r9d
    vpbroadcastd xmm2, xmm2
    vpmovzxbw ymm2, xmm2
    vpsllw ymm3, ymm2, 8
    vpsubw ymm3, ymm3, ymm2
    vpaddw ymm3, ymm3, [rip + .Lalpha_add]
    vmovdqa ymm4, [rip + .Lalpha_div]
    vmovdqa xmm5, [rip + .Lalpha_255]
.Lflatten:
    vmovdqu xmm0, [rcx]
    vptest xmm0, xmm5
    jc .Lopaque
    vpmovzxbw ymm0, xmm0
    vpshuflw ymm1, ymm0, 255
    vpshufhw ymm1, ymm1, 255
    vpor ymm0, ymm0, [rip + .Lalpha_words]
    vpsubw ymm0, ymm0, ymm2
    vpmullw ymm0, ymm0, ymm1
    vpaddw ymm0, ymm0, ymm3
    vpmulhuw ymm0, ymm0, ymm4
    vextracti128 xmm1, ymm0, 1
    vpackuswb xmm0, xmm0, xmm1
    test r10d, r10d
    jnz .Lrgb
    vmovdqu [rdx], xmm0
    jmp .Lnext_rgba
.Lopaque:
    test r10d, r10d
    jnz .Lrgb
.Lnext_rgba:
    add rdx, 16
    jmp .Lnext_pixel
.Lrgb:
    vpshufb xmm0, xmm0, [rip + .Lalpha_strip]
    vmovq [rdx], xmm0
    vpextrd dword ptr [rdx + 8], xmm0, 2
    add rdx, 12
.Lnext_pixel:
    add rcx, 16
    sub r8, 16
    jnz .Lflatten
    vzeroupper
    ret

# 알파를 곱했던 색을 되돌린다. 알파가 0이면 입력을 그대로 쓰고 0으로 나누지 않는다.
# 255 이하의 몫은 정수가 아니면 가장 가까운 정수와 적어도 1/255 차이다. 실수 나눗셈 뒤 버려도 같다.
.p2align 5
.Lalpha_one32:
    .fill 8, 4, 1
.p2align 4
.globl oc_unpremultiply
oc_unpremultiply:
    vpxor ymm5, ymm5, ymm5
.Lunpremul:
    vpmovzxbd ymm0, qword ptr [rcx]
    vpshufd ymm1, ymm0, 255
    vpcmpeqd ymm4, ymm1, ymm5
    vpmaxud ymm1, ymm1, [rip + .Lalpha_one32]
    vpslld ymm2, ymm0, 8
    vpsubd ymm2, ymm2, ymm0
    vpsrld ymm3, ymm1, 1
    vpaddd ymm2, ymm2, ymm3
    vcvtdq2ps ymm1, ymm1
    vcvtdq2ps ymm2, ymm2
    vdivps ymm2, ymm2, ymm1
    vcvttps2dq ymm2, ymm2
    vpblendd ymm2, ymm2, ymm0, 0x88
    vpblendvb ymm2, ymm2, ymm0, ymm4
    vextracti128 xmm3, ymm2, 1
    vpackssdw xmm2, xmm2, xmm3
    vpackuswb xmm2, xmm2, xmm2
    vmovq [rcx], xmm2
    add rcx, 8
    sub rdx, 8
    jnz .Lunpremul
    vzeroupper
    ret
