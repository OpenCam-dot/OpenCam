.text
.p2align 5
.Lmix_half:
    .fill 8, 4, 0x3f000000
.Lmix_one:
    .fill 8, 4, 0x3f800000
.Lmix_soft:
    .fill 8, 4, 0x3f333333
.Lmix_scale:
    .fill 8, 4, 0x437f0000
.Lmix_alpha:
    .fill 4, 4, 0xff000000

# 두 픽셀씩 실수로 바꿔 원래 필터와 같은 순서로 섞는다.
# RCX는 그림, RDX는 길이, R8은 두 번째 그림 또는 회색값이다.
# 세기는 XMM3 하나 또는 픽셀마다 실수 하나를 담은 R9의 배열이다.
.macro oc_blend name, alpha=0, mask=0
.p2align 4
.globl oc_\name
oc_\name:
.ifc \name,mask_gain
    mov r9, r8
.endif
.if \mask == 0
    vbroadcastss ymm3, xmm3
.endif
.ifc \name,fade
    vmovd xmm4, r8d
    vpbroadcastd ymm4, xmm4
    vcvtdq2ps ymm4, ymm4
.endif
.ifc \name,trail
    vmovaps ymm4, [rip + .Lmix_one]
    vsubps ymm4, ymm4, ymm3
.endif
.Lmix_\name:
    vpmovzxbd ymm0, qword ptr [rcx]
    vcvtdq2ps ymm0, ymm0
.if \mask
    vbroadcastss ymm3, dword ptr [r9]
    vbroadcastss ymm4, dword ptr [r9 + 4]
    vblendps ymm3, ymm3, ymm4, 0xf0
    add r9, 8
.endif
.ifc \name,mask_gain
    vmulps ymm0, ymm0, ymm3
.else
.ifc \name,fade
    vmovaps ymm1, ymm4
.else
    vpmovzxbd ymm1, qword ptr [r8]
    vcvtdq2ps ymm1, ymm1
    add r8, 8
.endif
.ifc \name,trail
    vmulps ymm0, ymm0, ymm4
    vmulps ymm1, ymm1, ymm3
    vaddps ymm0, ymm0, ymm1
.else
.ifc \name,shine
    vmovaps ymm4, [rip + .Lmix_one]
    vdivps ymm0, ymm0, [rip + .Lmix_scale]
    vdivps ymm1, ymm1, [rip + .Lmix_scale]
    vsubps ymm0, ymm4, ymm0
    vmulps ymm1, ymm1, ymm3
    vsubps ymm1, ymm4, ymm1
    vmulps ymm0, ymm0, ymm1
    vsubps ymm0, ymm4, ymm0
    vmulps ymm0, ymm0, [rip + .Lmix_scale]
.else
.ifc \name,bloom
    vdivps ymm0, ymm0, [rip + .Lmix_scale]
    vdivps ymm1, ymm1, [rip + .Lmix_scale]
.endif
    vsubps ymm1, ymm1, ymm0
    vmulps ymm1, ymm1, ymm3
.ifc \name,bloom
    vmulps ymm1, ymm1, [rip + .Lmix_soft]
.endif
    vaddps ymm0, ymm0, ymm1
.ifc \name,bloom
    vmulps ymm0, ymm0, [rip + .Lmix_scale]
.endif
.endif
.endif
.endif
    # 0 미만은 마지막에 0으로 잘라내므로 양수만 반올림하면 된다.
    vcvttps2dq ymm1, ymm0
    vcvtdq2ps ymm2, ymm1
    vsubps ymm0, ymm0, ymm2
    vcmpps ymm0, ymm0, [rip + .Lmix_half], 13
    vpsubd ymm1, ymm1, ymm0
    vextracti128 xmm2, ymm1, 1
    vpackssdw xmm1, xmm1, xmm2
    vpackuswb xmm1, xmm1, xmm1
.if \alpha == 0
    vmovq xmm2, [rcx]
    vmovdqa xmm5, [rip + .Lmix_alpha]
    vpblendvb xmm1, xmm1, xmm2, xmm5
.endif
    vmovq [rcx], xmm1
    add rcx, 8
    sub rdx, 8
    jnz .Lmix_\name
    vzeroupper
    ret
.endm

oc_blend fade
oc_blend mix_rgb
oc_blend mix_rgba, 1
oc_blend mask_rgb, 0, 1
oc_blend mask_gain, 0, 1
oc_blend trail, 1
oc_blend bloom
oc_blend shine
.purgem oc_blend
