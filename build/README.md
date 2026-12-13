# 构建说明

本目录存放**复现本仓库 APK / IPA 所必需的、不在源码树里的那部分**：被修改的 smali、
打包脚本和 iOS 工程改动说明。配合本仓库源码，可从头构建出与 Release 中完全一致的二进制。

---

## Android APK

### 为什么需要这一层

Phira 的 Android 版由三方拼装而成：

1. `libphira.so` —— Rust 原生库，由本仓库源码 `cargo ndk` 编译；
2. Java/Kotlin 壳层 —— 官方 APK 内的 `classes.dex`，来自上游的 Android 工程；
3. 少量 smali 手改 —— 比赛版为了强制 120Hz 在 `MainActivity.onResume` 加了代码，**这是唯一不在源码树里的改动**。

因此复现步骤是：编译 `.so` → 解包官方同版本 APK → 覆盖 `.so` 和 `MainActivity.smali` → 重打包签名。

### 1. 交叉编译原生库

环境（本仓库使用的版本）：

| 项 | 版本 |
| --- | --- |
| Rust | nightly（见 `rust-toolchain.toml`） |
| Android NDK | r27c |
| cargo-ndk | 任意近期版本 |

```bash
export ANDROID_NDK_HOME=/path/to/android-ndk-r27c
cargo ndk -t arm64-v8a -o ./jnilibs build --release -p phira
# 产物：target/aarch64-linux-android/release/libphira.so
```

### 2. 解包官方 APK

使用与源码基线**同版本（v0.8.3）**的官方 APK：

```bash
java -jar apktool.jar d phira-v0.8.3.apk -o apk-src
cp build/android/MainActivity.smali apk-src/smali/org/flos/phiraccb/MainActivity.smali
```

`build/android/MainActivity.smali` 相对官方版本的全部改动，是在 `onResume` 中插入：

```smali
# 1) preferredRefreshRate：API 23+，告知 WindowManager 首选刷新率
invoke-virtual {p0}, Landroid/app/Activity;->getWindow()Landroid/view/Window;
move-result-object v0
invoke-virtual {v0}, Landroid/view/Window;->getAttributes()Landroid/view/WindowManager$LayoutParams;
move-result-object v1
const/high16 v2, 0x42f00000    # 120.0f
iput v2, v1, Landroid/view/WindowManager$LayoutParams;->preferredRefreshRate:F
invoke-virtual {v0, v1}, Landroid/view/Window;->setAttributes(Landroid/view/WindowManager$LayoutParams;)V

# 2) API 30+ 的 setFrameRate(F, I)，第二参数 1 = FIXED_SOURCE（强制切换显示模式）
:try_start_fr
const/4 v3, 0x1
const/high16 v2, 0x42f00000    # 120.0f
invoke-virtual {v0, v2, v3}, Landroid/view/Window;->setFrameRate(FI)V
:try_end_fr
.catch Ljava/lang/Throwable; {:try_start_fr .. :try_end_fr} :catch_fr
:catch_fr
```

另一处改动是包名/应用名：`AndroidManifest.xml` 中 `package` 改为 `org.flos.phiraccb`、
`android:label` 改为 `Phiraccb`，以便与官方版并存安装。

### 3. 打包签名

```bash
APK_SRC=./apk-src KEYSTORE=/path/to/your.keystore ./build/package-android.sh ./out.apk
```

脚本见 [`package-android.sh`](./package-android.sh)，内部流程为 `apktool b` → `zipalign -p 4` → `apksigner`。

---

## iOS IPA（未签名）

iOS **不需要**额外的手改 smali 层，改动全部在本仓库源码树内：

| 文件 | 改动 |
| --- | --- |
| `phira.app/Info.plist` | 新建：`CFBundleExecutable = phira-main`，允许 http 明文（连自建比赛服务器） |
| `phira.xcodeproj/project.pbxproj` | bundle id → `org.flos.phiraccb`；显示名 → `Phiraccb` |
| `deps/prpr-miniquad/src/native/ios.rs` | 资源加载增加 `std::fs` 直读回退 |
| `deps/inputbox/src/backend/ios.rs` | 顶层 ViewController 兜底 |

构建方式见 [`.github/workflows/ios.yml`](../.github/workflows/ios.yml)（macOS runner 上 `xcodebuild archive` 后
手动打包成 Payload 目录再 zip 成 ipa）。本地构建同理，需要 macOS + Xcode。

产物为**未签名 IPA**，安装时由用户使用 AltStore / Sideloadly / TrollStore 等工具自行签名，
本仓库不提供证书，也不分发已签名的 IPA。

---

## 产物与源码的对应关系

| Release tag | 二进制 | 源码 |
| --- | --- | --- |
| `v0.8.3-comp1` | `Phiraccb-unsigned.ipa` | 该 tag 快照 |
| `v0.8.3-comp5` | `Phiraccb-v0.8.3-comp5.apk`、`Phiraccb-unsigned.ipa` | 该 tag 快照 / Release 内 `Phiraccb-v0.8.3-comp5-source.zip` |

任何时候都可以用下面的命令取到与某个 tag 完全对应的源码：

```bash
git archive --format=zip --prefix=phira/ v0.8.3-comp5 -o source.zip
```

许可证与修改声明见仓库根的 [`NOTICE.md`](../NOTICE.md)。
