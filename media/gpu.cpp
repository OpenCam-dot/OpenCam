// MP4 전용 작업 프로세스. 본체와 같은 장치에서 NV12 한 장을 공유한다.
// 각 장을 인코더가 소유한 별도 텍스처에 복사하고 나서 본체에 쓰기 권한을 돌려준다.
#define NOMINMAX
#include <windows.h>
#include <d3d11_1.h>
#include <cstdint>
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/hwcontext_d3d11va.h>
#include <libavutil/opt.h>
}

static bool receive(void *dst, DWORD size) {
    auto p = static_cast<uint8_t *>(dst);
    while (size) {
        DWORD n = 0;
        if (!ReadFile(GetStdHandle(STD_INPUT_HANDLE), p, size, &n, nullptr) || !n)
            return false;
        p += n;
        size -= n;
    }
    return true;
}

struct Video {
    ID3D11Device *device = nullptr;
    ID3D11DeviceContext *context = nullptr;
    ID3D11Texture2D *image = nullptr;
    IDXGIKeyedMutex *key = nullptr;
    AVFormatContext *out = nullptr;
    AVCodecContext *codec = nullptr;
    AVStream *track = nullptr;
    AVFrame *frame = av_frame_alloc();
    AVPacket *packet = av_packet_alloc();
    int64_t pts = 0;

    ~Video() {
        if (out) {
            avio_closep(&out->pb);
            avformat_free_context(out);
        }
        av_packet_free(&packet);
        av_frame_free(&frame);
        avcodec_free_context(&codec);
        if (key) key->Release();
        if (image) image->Release();
        if (context) context->Release();
        if (device) device->Release();
    }

    bool connect(HANDLE handle) {
        if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION,
                &device, nullptr, &context)))
            return false;
        ID3D11Device1 *dev = nullptr;
        if (FAILED(device->QueryInterface(IID_PPV_ARGS(&dev))))
            return false;
        HRESULT hr = dev->OpenSharedResource1(handle, IID_PPV_ARGS(&image));
        dev->Release();
        return SUCCEEDED(hr) && SUCCEEDED(image->QueryInterface(IID_PPV_ARGS(&key)));
    }

    bool open(const char *path, int fps, int qp, bool faststart) {
        D3D11_TEXTURE2D_DESC d{};
        image->GetDesc(&d);
        if (d.Format != DXGI_FORMAT_NV12 || d.ArraySize != 1 || d.MipLevels != 1 ||
            d.SampleDesc.Count != 1 || d.Width % 2 || d.Height % 2 ||
            fps < 1 || fps > 100 || qp < 11 || qp > 51)
            return false;
        const AVCodec *enc = avcodec_find_encoder_by_name("h264_nvenc");
        if (!enc || !frame || !packet || !(codec = avcodec_alloc_context3(enc)))
            return false;

        AVBufferRef *gpu = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_D3D11VA);
        if (!gpu) return false;
        auto hw = reinterpret_cast<AVHWDeviceContext *>(gpu->data);
        auto dx = static_cast<AVD3D11VADeviceContext *>(hw->hwctx);
        device->AddRef();
        dx->device = device;
        if (av_hwdevice_ctx_init(gpu) >= 0)
            codec->hw_frames_ctx = av_hwframe_ctx_alloc(gpu);
        av_buffer_unref(&gpu);
        if (!codec->hw_frames_ctx) return false;
        auto pool = reinterpret_cast<AVHWFramesContext *>(codec->hw_frames_ctx->data);
        pool->format = codec->pix_fmt = AV_PIX_FMT_D3D11;
        pool->sw_format = AV_PIX_FMT_NV12;
        pool->width = codec->width = d.Width;
        pool->height = codec->height = d.Height;
        codec->time_base = {1, fps};
        codec->framerate = {fps, 1};
        codec->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
        // h264.rs의 실시간 설정과 맞춘다. B프레임과 키프레임 간격은 인코더가 정한다.
        if (av_hwframe_ctx_init(codec->hw_frames_ctx) < 0 ||
            av_opt_set(codec->priv_data, "preset", "p3", 0) < 0 ||
            av_opt_set(codec->priv_data, "rc", "constqp", 0) < 0 ||
            av_opt_set_int(codec->priv_data, "qp", qp, 0) < 0 ||
            avcodec_open2(codec, enc, nullptr) < 0)
            return false;
        if (avformat_alloc_output_context2(&out, nullptr, "mp4", path) < 0 ||
            !(track = avformat_new_stream(out, nullptr)) ||
            avcodec_parameters_from_context(track->codecpar, codec) < 0 ||
            avio_open(&out->pb, path, AVIO_FLAG_WRITE) < 0)
            return false;
        track->time_base = codec->time_base;
        track->avg_frame_rate = codec->framerate;
        if (faststart && av_opt_set(out->priv_data, "movflags", "+faststart", 0) < 0)
            return false;
        return avformat_write_header(out, nullptr) >= 0;
    }

    bool encode(AVFrame *next) {
        if (avcodec_send_frame(codec, next) < 0) return false;
        for (;;) {
            int rc = avcodec_receive_packet(codec, packet);
            if (rc == AVERROR(EAGAIN)) return next != nullptr;
            if (rc == AVERROR_EOF) return next == nullptr;
            if (rc < 0) return false;
            packet->duration = 1;
            av_packet_rescale_ts(packet, codec->time_base, track->time_base);
            packet->stream_index = track->index;
            if (av_interleaved_write_frame(out, packet) < 0) return false;
        }
    }

    bool write(uint32_t copies) {
        // WAIT_TIMEOUT도 양수이므로 S_OK인 경우에만 공유 화면을 사용한다.
        if (key->AcquireSync(1, 5000) != S_OK) return false;
        for (uint32_t i = 0; i < copies; ++i) {
            av_frame_unref(frame);
            if (av_hwframe_get_buffer(codec->hw_frames_ctx, frame, 0) < 0) return false;
            context->CopyResource(reinterpret_cast<ID3D11Texture2D *>(frame->data[0]), image);
            if (i + 1 == copies && key->ReleaseSync(0) != S_OK) return false;
            frame->pts = pts++;
            frame->duration = 1;
            if (!encode(frame)) return false;
        }
        return true;
    }
};

extern "C" int opencam_gpu_main(const char *path) {
    Video video;
    HANDLE handle;
    uint32_t options[3];
    if (!receive(&handle, sizeof(handle)) || !receive(options, sizeof(options)))
        return 1;
    bool connected = video.connect(handle);
    CloseHandle(handle);
    if (!connected || !video.open(path, options[0], options[1], options[2] != 0))
        return 2;
    DWORD n = 0;
    if (!WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), "1", 1, &n, nullptr) || n != 1)
        return 3;
    uint32_t copies;
    while (receive(&copies, sizeof(copies))) {
        if (!copies) {
            bool ok = video.pts && video.encode(nullptr) && av_write_trailer(video.out) >= 0;
            return avio_closep(&video.out->pb) >= 0 && ok ? 0 : 4;
        }
        if (!video.write(copies)) break;
    }
    return 5;
}
