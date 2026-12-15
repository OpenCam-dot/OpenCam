# 8×8 RGBA 블록. RCX의 행을 RDX 간격으로 읽고 R8에 R9 간격으로 쓴다.
# 간격이 음수면 그쪽을 끝부터 읽거나 쓴다. 화면 캡처일 때만 BGRA 색을 바꾼다.
vmovdqu ymm0, [rcx]
vmovdqu ymm1, [rcx + rdx]
lea r10, [rcx + 2*rdx]
vmovdqu ymm2, [r10]
vmovdqu ymm3, [r10 + rdx]
vpunpckldq ymm4, ymm0, ymm1
vpunpckhdq ymm5, ymm0, ymm1
vpunpckldq ymm6, ymm2, ymm3
vpunpckhdq ymm7, ymm2, ymm3
vpunpcklqdq ymm0, ymm4, ymm6
vpunpckhqdq ymm1, ymm4, ymm6
vpunpcklqdq ymm2, ymm5, ymm7
vpunpckhqdq ymm3, ymm5, ymm7

lea r10, [rcx + 4*rdx]
vmovdqu ymm4, [r10]
vmovdqu ymm5, [r10 + rdx]
lea r10, [r10 + 2*rdx]
vmovdqu ymm6, [r10]
vmovdqu ymm7, [r10 + rdx]
vpunpckldq ymm8, ymm4, ymm5
vpunpckhdq ymm9, ymm4, ymm5
vpunpckldq ymm10, ymm6, ymm7
vpunpckhdq ymm11, ymm6, ymm7
vpunpcklqdq ymm4, ymm8, ymm10
vpunpckhqdq ymm5, ymm8, ymm10
vpunpcklqdq ymm6, ymm9, ymm11
vpunpckhqdq ymm7, ymm9, ymm11

.if {bgra}
    vbroadcasti128 ymm8, xmmword ptr [r11]
    vpcmpeqd ymm9, ymm9, ymm9
    vpslld ymm9, ymm9, 24
    .irp pixel, ymm0, ymm1, ymm2, ymm3, ymm4, ymm5, ymm6, ymm7
        vpshufb \pixel, \pixel, ymm8
        vpor \pixel, \pixel, ymm9
    .endr
.endif

vperm2i128 ymm8, ymm0, ymm4, 0x20
vperm2i128 ymm9, ymm1, ymm5, 0x20
vperm2i128 ymm10, ymm2, ymm6, 0x20
vperm2i128 ymm11, ymm3, ymm7, 0x20
vmovdqu [r8], ymm8
vmovdqu [r8 + r9], ymm9
lea r10, [r8 + 2*r9]
vmovdqu [r10], ymm10
vmovdqu [r10 + r9], ymm11
vperm2i128 ymm8, ymm0, ymm4, 0x31
vperm2i128 ymm9, ymm1, ymm5, 0x31
vperm2i128 ymm10, ymm2, ymm6, 0x31
vperm2i128 ymm11, ymm3, ymm7, 0x31
lea r10, [r8 + 4*r9]
vmovdqu [r10], ymm8
vmovdqu [r10 + r9], ymm9
lea r10, [r10 + 2*r9]
vmovdqu [r10], ymm10
vmovdqu [r10 + r9], ymm11
