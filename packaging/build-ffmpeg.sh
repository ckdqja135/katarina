#!/bin/bash
# 앱에 넣을 FFmpeg(ffmpeg, ffprobe)를 소스에서 빌드한다.
#
#   packaging/build-ffmpeg.sh <macos|windows> <작업 폴더>
#
# - macos: 이 맥의 아키텍처용으로 빌드한다. pkg-config, meson, ninja가 필요하다.
# - windows: Linux에서 mingw-w64로 64비트 Windows용을 교차 빌드한다. mingw-w64, nasm, pkg-config,
#   meson, ninja가 필요하다.
#
# 외부 라이브러리는 H.264 인코더 x264, MP3 인코더 LAME, AV1 디코더 dav1d, PNG를 읽고 쓰는 데 필요한 zlib만 넣고,
# 나머지는 FFmpeg 자체 구성 요소만 쓴다(FFmpeg 자체 AV1 디코더는 하드웨어 가속이 있어야 동작한다).
# 운영체제 라이브러리 자동 감지와 네트워크 기능은 끈다. macOS는 운영체제의 VideoToolbox(하드웨어 H.264 인코더)만
# 켠다. 결과물은 GPL 2판 이상 조건으로 배포된다.
#
# 결과
#   <작업 폴더>/dist/     ffmpeg, ffprobe(Windows는 .exe)와 licenses/
#   <작업 폴더>/sources/  빌드에 쓴 소스 원본. 릴리스에 그대로 첨부한다(GPL 소스 제공).
set -euo pipefail

FFMPEG_VERSION=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
X264_COMMIT=b35605ace3ddf7c1a5d67a2eb553f034aef41d55
X264_SHA256=6eeb82934e69fd51e043bd8c5b0d152839638d1ce7aa4eea65a3fedcf83ff224
DAV1D_VERSION=1.5.5
DAV1D_SHA256=afc5378daba30eafd11d7b4f0ec863270d7b175f38393a2e1e0ff76f3a45c8b9
ZLIB_VERSION=1.4
ZLIB_SHA256=02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584
LAME_VERSION=3.100
LAME_SHA256=ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e

target="$1"
mkdir -p "$2"
work="$(cd "$2" && pwd)"
sources="$work/sources"
build="$work/build"
prefix="$work/prefix"
dist="$work/dist"
rm -rf "$build" "$prefix" "$dist"
mkdir -p "$sources" "$build" "$prefix" "$dist/licenses"

case "$target" in
    macos)
        # 앱(Rust)과 같은 최저 macOS 버전. 지정하지 않으면 빌드한 맥의 버전이 최저 버전이 된다.
        export MACOSX_DEPLOYMENT_TARGET=11.0
        x264_args=()
        lame_args=()
        dav1d_args=()
        zlib_chost=""
        # 내보내기의 하드웨어 인코딩. 운영체제 프레임워크만 쓰고 따로 넣는 라이브러리는 없다.
        ffmpeg_args=(--enable-videotoolbox)
        ldflags=""
        exe=""
        ;;
    windows)
        host=x86_64-w64-mingw32
        x264_args=(--host="$host" --cross-prefix="$host-" --enable-win32thread)
        lame_args=(--host="$host")
        dav1d_args=(--cross-file=package/crossfiles/x86_64-w64-mingw32.meson)
        zlib_chost="$host"
        ffmpeg_args=(--arch=x86_64 --target-os=mingw32 --cross-prefix="$host-" --enable-cross-compile --enable-w32threads)
        # mingw 런타임 DLL 없이 실행되도록 정적으로 링크한다.
        ldflags="-static"
        exe=".exe"
        ;;
    *)
        echo "usage: $0 <macos|windows> <work dir>" >&2
        exit 2
        ;;
esac

ffmpeg_tar="ffmpeg-$FFMPEG_VERSION.tar.xz"
x264_tar="x264-$X264_COMMIT.tar.bz2"
dav1d_tar="dav1d-$DAV1D_VERSION.tar.bz2"
zlib_tar="zlib-$ZLIB_VERSION.tar.gz"
lame_tar="lame-$LAME_VERSION.tar.gz"
fetch() { # <파일 이름> <주소> <sha256>
    [ -f "$sources/$1" ] || curl -fsSL -o "$sources/$1" "$2"
    echo "$3  $sources/$1" | shasum -a 256 -c -
}
fetch "$ffmpeg_tar" "https://ffmpeg.org/releases/$ffmpeg_tar" "$FFMPEG_SHA256"
fetch "$x264_tar" "https://code.videolan.org/videolan/x264/-/archive/$X264_COMMIT/$x264_tar" "$X264_SHA256"
fetch "$dav1d_tar" "https://code.videolan.org/videolan/dav1d/-/archive/$DAV1D_VERSION/$dav1d_tar" "$DAV1D_SHA256"
fetch "$zlib_tar" "https://github.com/madler/zlib/releases/download/v$ZLIB_VERSION/$zlib_tar" "$ZLIB_SHA256"
fetch "$lame_tar" "https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/$lame_tar" "$LAME_SHA256"
tar -xf "$sources/$ffmpeg_tar" -C "$build"
tar -xf "$sources/$x264_tar" -C "$build"
tar -xf "$sources/$dav1d_tar" -C "$build"
tar -xf "$sources/$zlib_tar" -C "$build"
tar -xf "$sources/$lame_tar" -C "$build"

jobs="$(getconf _NPROCESSORS_ONLN)"

# macOS 기본 bash(3.2)는 set -u에서 빈 배열을 펼치지 못해 ${a[@]+"${a[@]}"} 꼴로 쓴다.
(
    cd "$build/x264-$X264_COMMIT"
    ./configure --prefix="$prefix" --enable-static --disable-cli ${x264_args[@]+"${x264_args[@]}"}
    make -j"$jobs"
    make install
)

(
    cd "$build/dav1d-$DAV1D_VERSION"
    meson setup _build --prefix="$prefix" --libdir=lib --buildtype=release --default-library=static \
        -Denable_tools=false -Denable_tests=false -Denable_examples=false \
        ${dav1d_args[@]+"${dav1d_args[@]}"}
    ninja -C _build install
)

# 인코더 라이브러리만 쓰므로 명령줄 프로그램과 디코더는 빼고 빌드한다.
(
    cd "$build/lame-$LAME_VERSION"
    ./configure --prefix="$prefix" --enable-static --disable-shared --disable-frontend --disable-decoder \
        ${lame_args[@]+"${lame_args[@]}"}
    make -j"$jobs"
    make install
)

# 자동 감지를 끄므로 운영체제의 zlib은 쓰지 않고, 이 빌드의 정적 라이브러리를 넣는다.
(
    cd "$build/zlib-$ZLIB_VERSION"
    CHOST="$zlib_chost" ./configure --static --prefix="$prefix"
    make -j"$jobs"
    make install
)

# x264, dav1d, zlib은 이 빌드의 것만 찾는다(LAME은 pkg-config 없이 위의 include·lib 폴더에서 찾는다).
export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig"
(
    cd "$build/ffmpeg-$FFMPEG_VERSION"
    ./configure \
        --prefix="$prefix" \
        --pkg-config=pkg-config \
        --pkg-config-flags=--static \
        --extra-cflags="-I$prefix/include" \
        --extra-ldflags="-L$prefix/lib $ldflags" \
        --enable-gpl \
        --enable-libx264 \
        --enable-libmp3lame \
        --enable-libdav1d \
        --enable-zlib \
        --disable-autodetect \
        --disable-network \
        --disable-doc \
        --disable-ffplay \
        --disable-debug \
        ${ffmpeg_args[@]+"${ffmpeg_args[@]}"}
    make -j"$jobs"
    make install
)

cp "$prefix/bin/ffmpeg$exe" "$prefix/bin/ffprobe$exe" "$dist/"
cp "$build/ffmpeg-$FFMPEG_VERSION/LICENSE.md" "$dist/licenses/FFmpeg-LICENSE.md"
cp "$build/ffmpeg-$FFMPEG_VERSION/COPYING.GPLv2" "$dist/licenses/FFmpeg-COPYING.GPLv2"
cp "$build/x264-$X264_COMMIT/COPYING" "$dist/licenses/x264-COPYING"
cp "$build/dav1d-$DAV1D_VERSION/COPYING" "$dist/licenses/dav1d-COPYING"
cp "$build/zlib-$ZLIB_VERSION/LICENSE" "$dist/licenses/zlib-LICENSE"
cp "$build/lame-$LAME_VERSION/COPYING" "$dist/licenses/LAME-COPYING"
cat > "$dist/licenses/README.txt" <<EOF
Katarina에는 영상을 읽고 내보내는 데 쓰는 FFmpeg가 들어 있습니다.

- FFmpeg $FFMPEG_VERSION (https://ffmpeg.org)
- x264, 커밋 $X264_COMMIT (https://code.videolan.org/videolan/x264)
- LAME $LAME_VERSION (https://lame.sourceforge.io)
- dav1d $DAV1D_VERSION (https://code.videolan.org/videolan/dav1d)
- zlib $ZLIB_VERSION (https://zlib.net)

FFmpeg와 x264는 GNU 일반 공중 사용 허가서(GPL) 2판 이상, LAME은 GNU 라이브러리 일반 공중 사용 허가서(LGPL)
2판 이상, dav1d는 BSD 2조항 라이선스, zlib은 zlib 라이선스로 배포되며, 전문은 이 폴더에 있습니다. 다섯
프로그램의 소스 코드($ffmpeg_tar, $x264_tar, $lame_tar, $dav1d_tar, $zlib_tar)는 이 앱을 받은 GitHub 릴리스 페이지(https://github.com/ckdqja135/katarina/releases)에
함께 올려 두었습니다. 빌드 방법은 Katarina 저장소의 packaging/build-ffmpeg.sh에 있습니다.
EOF

rm -rf "$build" "$prefix"
ls -l "$dist"
