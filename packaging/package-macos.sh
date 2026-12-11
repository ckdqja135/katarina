#!/bin/bash
# Katarina.app을 만들어 dmg로 묶는다. `cargo build --release -p katarina-app` 뒤에 실행한다.
#
#   packaging/package-macos.sh <버전> <FFmpeg 폴더> <만들 dmg 경로>
#
# <FFmpeg 폴더>는 build-ffmpeg.sh가 만든 dist 폴더다(ffmpeg, ffprobe, licenses/).
# 앱은 실행 파일과 같은 폴더의 FFmpeg를 먼저 쓴다.
#
# 서명 인증서가 없으므로 ad-hoc 서명만 한다. 받은 사람은 처음 열 때
# 시스템 설정 → 개인정보 보호 및 보안에서 "그래도 열기"를 눌러야 한다.
set -euo pipefail

version="$1"
ffmpeg="$2"
out="$3"
root="$(cd "$(dirname "$0")/.." && pwd)"

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

app="$stage/Katarina.app"
mkdir -p "$app/Contents/MacOS"
mkdir -p "$app/Contents/Resources"
cp "$root/target/release/katarina" "$ffmpeg/ffmpeg" "$ffmpeg/ffprobe" "$app/Contents/MacOS/"
chmod +x "$app/Contents/MacOS/"*
cp -R "$ffmpeg/licenses" "$app/Contents/Resources/licenses"
# 앱에 넣은 글꼴(Inter, JetBrains Mono)의 라이선스.
cp "$root"/crates/katarina-app/assets/fonts/OFL-*.txt "$app/Contents/Resources/licenses/"
# NSMicrophoneUsageDescription: 보이스오버 녹음. 이 글이 없으면 macOS가 마이크를 열지 못하게 한다.
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Katarina</string>
  <key>CFBundleDisplayName</key>
  <string>Katarina</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.ckdqja135.katarina</string>
  <key>CFBundleExecutable</key>
  <string>katarina</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSMicrophoneUsageDescription</key>
  <string>타임라인에 보이스오버를 녹음할 때 마이크를 씁니다.</string>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist"

# 안에 든 실행 파일을 먼저 서명하고 번들 전체(Info.plist 포함)를 서명한다.
# 번들 서명이 없으면 macOS가 손상된 앱으로 본다.
codesign --force --sign - "$app/Contents/MacOS/ffmpeg" "$app/Contents/MacOS/ffprobe"
codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"

ln -s /Applications "$stage/Applications"
rm -f "$out"
hdiutil create -volname Katarina -srcfolder "$stage" -format UDZO "$out"
