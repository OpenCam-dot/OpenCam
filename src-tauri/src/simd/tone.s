.text
.p2align 5
.Ltone_one:
    .fill 8, 4, 0x3f800000
.Ltone_half:
    .fill 8, 4, 0x3f000000
.Ltone_scale:
    .fill 8, 4, 0x437f0000
.Ltone_alpha:
    .fill 8, 4, 0xff000000
.Ltone_r:
    .fill 8, 4, 0x3e991687
.Ltone_g:
    .fill 8, 4, 0x3f1645a2
.Ltone_b:
    .fill 8, 4, 0x3de978d5
.Lsepia_r:
    .float 0.393, 0.349, 0.272, 0, 0.393, 0.349, 0.272, 0
.Lsepia_g:
    .float 0.769, 0.686, 0.534, 0, 0.769, 0.686, 0.534, 0
.Lsepia_b:
    .float 0.189, 0.168, 0.131, 0, 0.189, 0.168, 0.131, 0

# YMM 레지스터의 양쪽에 한 픽셀씩 놓고 채널별로 다른 계수를 곱한다.
.macro oc_tone name, coeff
.p2align 4
.globl oc_\name
oc_\name:
.ifc \name,duotone
    vmovd xmm4, r8d
    vmovd xmm5, r9d
    vpbroadcastd xmm4, xmm4
    vpbroadcastd xmm5, xmm5
    vpmovzxbd ymm4, xmm4
    vpmovzxbd ymm5, xmm5
    vcvtdq2ps ymm4, ymm4
    vcvtdq2ps ymm5, ymm5
    vsubps ymm5, ymm5, ymm4
.else
    vbroadcastss ymm4, xmm2
.ifc \name,sepia
    vmovaps ymm5, [rip + .Ltone_one]
    vsubps ymm5, ymm5, ymm4
.endif
.endif
.Ltone_\name:
    vpmovzxbd ymm0, qword ptr [rcx]
    vcvtdq2ps ymm0, ymm0
    vpermilps ymm1, ymm0, 0
    vpermilps ymm2, ymm0, 0x55
    vpermilps ymm3, ymm0, 0xaa
    vmulps ymm1, ymm1, [rip + .L\coeff\()_r]
    vmulps ymm2, ymm2, [rip + .L\coeff\()_g]
    vmulps ymm3, ymm3, [rip + .L\coeff\()_b]
    vaddps ymm1, ymm1, ymm2
    vaddps ymm1, ymm1, ymm3
.ifc \name,sepia
    vmulps ymm0, ymm0, ymm5
    vmulps ymm1, ymm1, ymm4
    vaddps ymm0, ymm0, ymm1
.endif
.ifc \name,saturation
    vsubps ymm0, ymm0, ymm1
    vmulps ymm0, ymm0, ymm4
    vaddps ymm0, ymm1, ymm0
.endif
.ifc \name,duotone
    vdivps ymm1, ymm1, [rip + .Ltone_scale]
    vmulps ymm1, ymm5, ymm1
    vaddps ymm0, ymm4, ymm1
.endif
    vcvttps2dq ymm1, ymm0
    vcvtdq2ps ymm2, ymm1
    vsubps ymm0, ymm0, ymm2
    vcmpps ymm0, ymm0, [rip + .Ltone_half], 13
    vpsubd ymm1, ymm1, ymm0
    vextracti128 xmm2, ymm1, 1
    vpackssdw xmm1, xmm1, xmm2
    vpackuswb xmm1, xmm1, xmm1
    vmovq xmm2, [rcx]
    vmovdqa xmm3, [rip + .Ltone_alpha]
    vpblendvb xmm1, xmm1, xmm2, xmm3
    vmovq [rcx], xmm1
    add rcx, 8
    sub rdx, 8
    jnz .Ltone_\name
    vzeroupper
    ret
.endm
oc_tone saturation, tone
oc_tone sepia, sepia
oc_tone duotone, tone
.purgem oc_tone
