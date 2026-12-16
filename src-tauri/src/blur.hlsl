// 가로와 세로를 번갈아 3회씩 적용한다. CPU와 똑같이 매번 나머지를 버린다.
Texture2D<uint4> source : register(t0);
RWTexture2D<uint4> target : register(u0);
cbuffer BlurParams : register(b0) {
    int width, height, radius, stepIndex;
};

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    int2 pos = id.xy;
    if (pos.x >= width || pos.y >= height) return;
    uint4 sum = 0;
    for (int k = -radius; k <= radius; k++) {
        int2 delta = (stepIndex & 1) ? int2(0, k) : int2(k, 0);
        uint4 p = source[clamp(pos + delta, 0, int2(width - 1, height - 1))];
        // 투명한 픽셀의 색이 번지지 않도록 맨 처음에만 알파를 곱한다.
        if (stepIndex == 0) p.rgb = (p.rgb * p.a + 127u) / 255u;
        sum += p;
    }
    uint4 q = sum / (uint)(radius * 2 + 1);
    if (stepIndex == 5 && q.a > 0 && q.a < 255)
        q.rgb = min(255u, (q.rgb * 255u + q.a / 2u) / q.a);
    target[pos] = q;
}
