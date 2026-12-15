#!/usr/bin/env bash
# Git for Windows에서 실행한다. 도구와 결과물은 모두 이 저장소 빌드 폴더에 둔다.
set -euo pipefail
cd "src-tauri/target/$1"
work=$PWD
llvm=$work/llvm-mingw-20261202-ucrt-x86_64
export PATH="$llvm/bin:$work/clang64/bin:$work/usr/bin:$PATH"
export PKG_CONFIG_LIBDIR="$(cygpath -am "$work/clang64/lib/pkgconfig")"
export TMPDIR="$work/tmp"
mkdir -p tmp build out
export PKG_CONFIG_PATH=""
pkgconf --static --exists x264 vpx aom vpl ffnvcodec zlib
cd build
if [[ ! -f ffbuild/config.mak ]]; then
    ../ffmpeg-9.1/configure --target-os=mingw32 --arch=x86_64 --cc=clang --cxx=clang++ \
        --ar=llvm-ar --ranlib=llvm-ranlib --nm=llvm-nm --windres=llvm-windres --strip=llvm-strip \
        --disable-autodetect --disable-doc --disable-debug --disable-shared --enable-static \
        --enable-gpl --enable-version3 --disable-network --disable-everything \
        --disable-ffprobe --disable-ffplay --pkg-config=pkgconf --pkg-config-flags=--static \
        --extra-ldflags=-static --extra-libs=-lc++ --extra-cflags=-I../clang64/include \
        --enable-libx264 --enable-libvpx --enable-libaom --enable-zlib \
        --enable-ffnvcodec --enable-nvenc --enable-amf --enable-libvpl --enable-d3d11va \
        --enable-protocol=file,pipe --enable-indev=lavfi \
        --enable-demuxer=mov,matroska,avi,asf,flv,mpegps,mpegts,m4v,h264,hevc,av1,rawvideo,pcm_s16le,aac \
        --enable-muxer=mp4,mov,webm,avif,null,rawvideo,image2pipe,pcm_s16le,avi,m4v,matroska \
        --enable-encoder=libx264,h264_nvenc,h264_amf,h264_qsv,libvpx_vp9,libaom_av1,aac,pcm_s16le,png,rawvideo,wrapped_avframe,mpeg4,ffv1 \
        --enable-decoder=h264,hevc,vp8,vp9,libvpx_vp9,libaom_av1,mpeg1video,mpeg2video,mpeg4,msmpeg4v1,msmpeg4v2,msmpeg4v3,h263,flv,vc1,wmv1,wmv2,wmv3,mjpeg,dvvideo,prores,ffv1,rawvideo,wrapped_avframe,png,aac,pcm_s16le \
        --enable-parser=h264,hevc,mpeg4video,mpegvideo,mjpeg,vc1,vp8,vp9,av1,aac \
        --enable-bsf=aac_adtstoasc,extract_extradata,h264_mp4toannexb,hevc_mp4toannexb,vp9_superframe,vp9_superframe_split \
        --enable-filter=aresample,aformat,anull,atrim,asetpts,format,fps,scale,trim,pad,transpose,hflip,vflip,setsar,null,color,testsrc,drawbox,setpts
fi
make -j"$2" -f ../../../../media/worker.mk opencam
