# NOTICE — Phiraccb（比赛版 Phira）

本仓库是 **[TeamFlos/phira](https://github.com/TeamFlos/phira) v0.8.3** 的**修改版（fork）**，
面向线下节奏游戏比赛的记分与房间流程做了定制，并以 `Phiraccb` 名义发布 Android APK 与 iOS IPA。

## 上游项目

| 项 | 内容 |
| --- | --- |
| 名称 | Phira |
| 作者 | TeamFlos 及全体贡献者 |
| 仓库 | https://github.com/TeamFlos/phira |
| 本仓库的基线版本 | `v0.8.3`（tag） |
| 上游许可证 | **GNU General Public License v3.0 only (GPL-3.0-only)** |

本仓库完整保留了上游的 `LICENSE`（GPL-3.0 全文）与全部原始版权声明。

## 许可证

本修改版与上游保持一致，**整体以 GNU GPL v3 发布**，条款见 [LICENSE](./LICENSE)。

- 你可以自由地使用、修改、再分发本软件，包括商业用途。
- 再分发（包括分发编译好的 APK / IPA）时，**必须同时提供本仓库对应版本的完整源码**，
  并以 GPL-3.0 授权你的再分发对象，同时保留本 NOTICE 与 LICENSE。
- 本仓库**不附加任何额外限制**：不禁止二次分发、不限制使用场景、不要求署名之外的任何条件。

## 修改清单（相对 v0.8.3）

修改自 2026-12-05 开始，最近一次修改 2026-12-13。完整逐次提交见本仓库 git 历史，
可用 `git log v0.8.3..main` 查看。

### 比赛模式（核心）

| 文件 | 修改内容 |
| --- | --- |
| `prpr/src/scene/game.rs` | 新增 `set_comp_mode()` 比赛模式标记；比赛模式下结算时直接 `Pop` 回房间并携带成绩，跳过 EndingScene；在 `State::Ending` 分支记录本局成绩（修复读取到上一局残数据的问题）；退出时记录 0 分防止流程卡死 |
| `prpr/src/judge.rs` | `PlayResult` 增加 `Default` 派生；`commit()` 记录全部判定偏差；`result()` 计算判定偏差标准差 `std`，供比赛上报「±误差」 |

### 帧率 / 平台适配

| 文件 | 修改内容 |
| --- | --- |
| `deps/prpr-miniquad/src/native/android.rs` | 新增 `request_high_frame_rate()`：通过 `ANativeWindow_setFrameRateWithChangeStrategy(window, 120, FIXED_SOURCE, ALWAYS)` 申请 120Hz，低版本降级为 `ANativeWindow_setFrameRate`；MainThreadState 每 30 帧重新申请一次，避免被系统回落 |
| `deps/inputbox/src/backend/ios.rs` | `get_top_view_controller` 在 scene 中取不到时回退到 `UIApplication.keyWindow`，修复 iOS 上文件选择器弹不出来 |
| `deps/prpr-miniquad/src/native/ios.rs` | `load_file` 增加 `std::fs` 直读回退路径，修复 iOS 上 `NSBundle` 不递归子目录导致资源加载失败（黑屏） |
| `deps/prpr-macroquad/Cargo.toml` | 移除 `quad-snd` 依赖（与 `sasa`/`alsa-sys` 的 `links` 冲突，导致 Android 交叉编译失败） |

### 资源包「传输码」

| 文件 | 修改内容 |
| --- | --- |
| `phira/src/page/respack.rs` | 新增「传输码」入口：输入码后从比赛服务器下载资源包并自动导入、启用 |
| `phira/src/scene/main.rs` | 抽出 `import_respack_from_zip()`，本地导入与传输码下载共用同一套校验（`info.yml` / 9 图 / 音频） |

### 打包

| 文件 | 修改内容 |
| --- | --- |
| `phira.app/Info.plist` | 新建 iOS 应用描述文件（`CFBundleExecutable = phira-main`，允许 http 明文，用于连接自建比赛服务器） |
| `phira.xcodeproj/project.pbxproj` | bundle id 改为 `org.flos.phiraccb`，显示名改为 `Phiraccb` |
| `build/` 目录 | 新增 Android APK 重打包所需的修改后 `MainActivity.smali`、打包脚本与构建说明 |

> 说明：`apk-src` 的其余部分取自官方发布的 v0.8.3 APK 反编译产物（官方 APK 本身即由本 GPL 项目编译而来），
> 因此仅需公开**被修改的文件**即可完整复现同一份 APK。相关文件见 [`build/`](./build/)。

### 未包含在本仓库的部分

比赛服务端（`index.js` + 三个网页）是独立的 Node.js 服务，通过 HTTP/WebSocket 与本客户端通信，
不包含任何 Phira 源码，**不属于本项目的衍生作品**，因此未在本仓库公开。

## 二进制发行版与源码的对应关系

每份二进制都与**同名 tag 的源码快照**一一对应；当前版本的 Release 还额外附带 `source.zip` 便于直接下载。

| Release tag | 附件 | 说明 |
| --- | --- | --- |
| `v0.8.3-comp1` | `Phiraccb-unsigned.ipa` | 首个公开构建，仅 iOS 未签名 IPA |
| `v0.8.3-comp5` | `Phiraccb-v0.8.3-comp5.apk`、`Phiraccb-unsigned.ipa`、`Phiraccb-v0.8.3-comp5-source.zip` | 当前版本：含资源包「传输码」、120Hz 帧率修复、iOS 导入修复 |

如果你只拿到了 APK/IPA 而没有源码，请到本仓库的 Releases 页面下载同名 `source.zip`，
或在对应 tag 上执行 `git archive --format=zip --prefix=phira/ v0.8.3-comp5`。

## 商标与隶属关系

「Phira」名称、图标及官方美术资源归 TeamFlos 所有。本仓库是**第三方修改版**，
与 TeamFlos 官方**无隶属关系**，也**不代表官方认可或背书**。
包名 `org.flos.phiraccb` 仅为在比赛中与官方版共存而临时使用，不表示归属。

## 构建

见 [`build/README.md`](./build/README.md)。

## 联系

通过本仓库的 GitHub Issues 反馈。
