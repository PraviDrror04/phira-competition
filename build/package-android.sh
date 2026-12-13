#!/bin/bash
# 打包 Phiraccb 比赛版 APK
#
# 前置条件：
#   1. 已用 cargo-ndk 编译出 libphira.so（见 build/README.md）
#   2. 已用 apktool 解包官方 v0.8.3 APK 到 $APK_SRC
#   3. 已用 build/android/MainActivity.smali 覆盖 $APK_SRC/smali/org/flos/phiraccb/MainActivity.smali
#
# 用法：
#   APK_SRC=/path/to/apk-src KEYSTORE=/path/to/keystore ./build/package-android.sh [输出.apk]
set -e

# ---- 可配置项（按需用环境变量覆盖）----
PHIRA_ROOT=${PHIRA_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}
APK_SRC=${APK_SRC:?请设置 APK_SRC 为 apktool 解包目录}
KEYSTORE=${KEYSTORE:?请设置 KEYSTORE 为签名用 keystore 路径}
KS_PASS=${KS_PASS:-phiracomp}
KEY_PASS=${KEY_PASS:-phiracomp}
BUILD_TOOLS=${BUILD_TOOLS:-$ANDROID_HOME/build-tools/34.0.0}
NDK_ABI=${NDK_ABI:-arm64-v8a}

OUT=${1:-$PHIRA_ROOT/build/Phiraccb.apk}
SO=$PHIRA_ROOT/target/aarch64-linux-android/release/libphira.so

export PATH="$BUILD_TOOLS:$PATH"
command -v zipalign >/dev/null || { echo "找不到 zipalign，请设置 BUILD_TOOLS 指向 build-tools 目录"; exit 1; }
command -v apksigner >/dev/null || command -v apksigner.bat >/dev/null || { echo "找不到 apksigner"; exit 1; }

echo "[1/4] 复制 libphira.so（$(stat -c %y "$SO" | cut -d. -f1)，$(stat -c %s "$SO") 字节）"
cp -f "$SO" "$APK_SRC/lib/$NDK_ABI/libphira.so"

echo "[2/4] apktool 重新打包"
cd "$APK_SRC/.."
rm -f build-unsigned.apk build-aligned.apk
java -jar apktool.jar b "$(basename "$APK_SRC")" -o build-unsigned.apk

echo "[3/4] zipalign"
zipalign -f -p 4 build-unsigned.apk build-aligned.apk

echo "[4/4] 签名"
SIGNER=apksigner
command -v apksigner >/dev/null || SIGNER=apksigner.bat
"$SIGNER" sign --ks "$KEYSTORE" --ks-pass "pass:$KS_PASS" --key-pass "pass:$KEY_PASS" \
  --v4-signing-enabled false --out "$OUT" build-aligned.apk
"$SIGNER" verify --print-certs "$OUT" | head -4

ls -la "$OUT"
echo "OK -> $OUT"
