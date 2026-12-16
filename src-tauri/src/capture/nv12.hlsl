// 내장 FFmpeg의 RGB24 → NV12와 같은 순서로 반올림한다.
// 색차는 가로 두 픽셀을 합친 뒤 세로 여덟 줄을 섞는다.
// 같은 코드를 두 번 컴파일한다. Y를 정의하면 밝기, 생략하면 색차를 쓴다.
Texture2D<float4> rgbImage : register(t0);

int3 loadRgb(int2 xy) {
    return (int3)round(rgbImage[xy].rgb * 255.0);
}

#ifdef Y
RWTexture2D<uint> luminance : register(u0);

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint w, h;
    rgbImage.GetDimensions(w, h);
    if (id.x >= w || id.y >= h) return;
    int3 c = loadRgb(int2(id.xy));
    int y = (8414*c.r + 16519*c.g + 3208*c.b + 524288 + 256) >> 9;
    luminance[id.xy] = (y + 32) >> 6;
}
#else
RWTexture2D<uint2> chroma : register(u0);
static const int weights[8] = { -58, -172, 492, 1786, 1786, 492, -172, -58 };

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint w, h;
    rgbImage.GetDimensions(w, h);
    if (id.x >= w / 2 || id.y >= h / 2) return;
    int2 sum = 131072;
    [unroll] for (int k = 0; k < 8; k++) {
        // 첫 줄과 끝 줄 바깥은 가장 가까운 줄을 반복한다.
        int2 xy = int2(id.x * 2, clamp((int)id.y * 2 + k - 3, 0, (int)h - 1));
        int3 c = loadRgb(xy) + loadRgb(xy + int2(1, 0));
        int u = (-4865*c.r - 9528*c.g + 14392*c.b + 8388608 + 512) >> 10;
        int v = (14392*c.r - 12061*c.g - 2332*c.b + 8388608 + 512) >> 10;
        sum += int2(u, v) * weights[k];
    }
    chroma[id.xy] = clamp(sum >> 18, 0, 255);
}
#endif
