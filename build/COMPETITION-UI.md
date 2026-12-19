# 比赛大厅 Android 构建（UI 改版）

该分支专门构建 Android arm64-v8a 测试 APK，不触发 iOS 构建。
比赛服务器协议、应用包名和原有 Java 壳层保持一致。新版界面显示比赛进度、选手名单分页、真实成绩和下载状态。

Actions 使用仓库 v0.8.3-comp5 比赛 APK 作为版本匹配的 Android 壳层，
核对 SHA-256 后替换本次从源代码编译的 libphira.so，重新对齐和签名。
每次构建会上传 APK、对应源码、提交 SHA 与 APK SHA-256。
APK 使用 CI 生成的测试签名；如果手机已经安装旧比赛版，签名不同将无法直接覆盖。
请先备份原有数据，再决定是否在测试设备安装。正式发布应使用原发行签名证书。

构建方式、依赖和 GPL 声明见原有 build/README.md、NOTICE.md 和 LICENSE。
