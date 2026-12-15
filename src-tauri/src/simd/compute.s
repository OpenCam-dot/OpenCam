.text
.p2align 5
.Lpcm_magnitude:
    .fill 8, 4, 0x7fffffff
.Lpcm_one:
    .fill 8, 4, 0x3f800000
.Lpcm_scale:
    .fill 8, 4, 0x46fffe00
.Lpcm_half:
    .fill 8, 4, 0x3f000000

.Lpcm_unit:
    .fill 8, 4, 0x30000000
.Lpcm_center:
    .rept 8
        .float 0.707
    .endr

# 실수 4쌍을 부호 있는 16비트 스테레오로 바꾼다.
# NaN은 무음이다. 중간값은 양수와 음수 모두 0에서 멀어지는 쪽으로 반올림한다.
.macro oc_store_pcm
    vcmpps ymm1, ymm0, ymm0, 7
    vandps ymm0, ymm0, ymm1
    vpsrad ymm1, ymm0, 31
    vandps ymm0, ymm0, [rip + .Lpcm_magnitude]
    vminps ymm0, ymm0, [rip + .Lpcm_one]
    vmulps ymm0, ymm0, [rip + .Lpcm_scale]
    vcvttps2dq ymm2, ymm0
    vcvtdq2ps ymm3, ymm2
    vsubps ymm0, ymm0, ymm3
    vcmpps ymm0, ymm0, [rip + .Lpcm_half], 13
    vpsubd ymm2, ymm2, ymm0
    vpxor ymm2, ymm2, ymm1
    vpsubd ymm2, ymm2, ymm1
    vextracti128 xmm3, ymm2, 1
    vpackssdw xmm2, xmm2, xmm3
    vmovdqu [rdx], xmm2
.endm

.p2align 4
.globl oc_stereo16
oc_stereo16:
    vmovups ymm0, [rcx]
    oc_store_pcm
    add rcx, 32
    add rdx, 16
    sub r8, 32
    jnz oc_stereo16
    vzeroupper
    ret

# 정수 표본은 부호 비트를 맨 위로 옮기고 2의 31제곱으로 나눈다.
.macro oc_read_pcm reg, offset, integer
    vmovdqu ymm4, [r9 + \offset]
    vpcmpeqd ymm5, ymm5, ymm5
    vpgatherdd \reg, [rcx + ymm4], ymm5
.if \integer
    vmovd xmm4, dword ptr [rsp + 48]
    vpslld \reg, \reg, xmm4
    vcvtdq2ps \reg, \reg
    vmulps \reg, \reg, [rip + .Lpcm_unit]
.endif
.endm

.macro oc_pcm name, integer
.p2align 4
.globl \name
\name:
    mov r10, [rsp + 40]
    mov r11d, [rsp + 56]
.Lnext_\name:
    oc_read_pcm ymm0, 0, \integer
    test r11d, r11d
    jz .Lstore_\name
    oc_read_pcm ymm1, 32, \integer
    oc_read_pcm ymm2, 64, \integer
    vmulps ymm1, ymm1, [rip + .Lpcm_center]
    vmulps ymm2, ymm2, [rip + .Lpcm_center]
    vaddps ymm0, ymm0, ymm1
    vaddps ymm0, ymm0, ymm2
.Lstore_\name:
    oc_store_pcm
    add rcx, r10
    add rdx, 16
    sub r8, 4
    jnz .Lnext_\name
    vzeroupper
    ret
.endm
oc_pcm oc_pcm_int, 1
oc_pcm oc_pcm_float, 0
.purgem oc_pcm
.purgem oc_read_pcm
.purgem oc_store_pcm

# 나머지 층. RCX에 누적, RDX는 입력, R8은 가중치, R9는 입력 채널 수.
# 출력 묶음을 레지스터에 계속 둔다. 곱셈과 덧셈을 나눠 Rust의 반올림 순서를 지킨다.
.macro oc_conv cols
.p2align 4
.globl oc_conv\cols
oc_conv\cols:
.if \cols == 4
    vmovups xmm0, [rcx]
.else
    vmovups ymm0, [rcx]
.endif
.if \cols == 9
    vmovss xmm1, [rcx + 32]
.elseif \cols >= 16
    vmovups ymm1, [rcx + 32]
.endif
.if \cols == 32
    vmovups ymm2, [rcx + 64]
    vmovups ymm3, [rcx + 96]
.endif
.Lconv\cols:
    test dword ptr [rdx], 0x7fffffff
    jz .Lnext_conv\cols
    vbroadcastss ymm4, [rdx]
.if \cols == 4
    vmulps xmm5, xmm4, [r8]
    vaddps xmm0, xmm0, xmm5
.else
    vmulps ymm5, ymm4, [r8]
    vaddps ymm0, ymm0, ymm5
.endif
.if \cols == 9
    vmulss xmm5, xmm4, [r8 + 32]
    vaddss xmm1, xmm1, xmm5
.elseif \cols >= 16
    vmulps ymm5, ymm4, [r8 + 32]
    vaddps ymm1, ymm1, ymm5
.endif
.if \cols == 32
    vmulps ymm5, ymm4, [r8 + 64]
    vaddps ymm2, ymm2, ymm5
    vmulps ymm5, ymm4, [r8 + 96]
    vaddps ymm3, ymm3, ymm5
.endif
.Lnext_conv\cols:
    add rdx, 4
    add r8, 4 * \cols
    dec r9
    jnz .Lconv\cols
.if \cols == 4
    vmovups [rcx], xmm0
.else
    vmovups [rcx], ymm0
.endif
.if \cols == 9
    vmovss [rcx + 32], xmm1
.elseif \cols >= 16
    vmovups [rcx + 32], ymm1
.endif
.if \cols == 32
    vmovups [rcx + 64], ymm2
    vmovups [rcx + 96], ymm3
.endif
    vzeroupper
    ret
.endm

oc_conv 32
oc_conv 16
oc_conv 9
oc_conv 4
.purgem oc_conv
