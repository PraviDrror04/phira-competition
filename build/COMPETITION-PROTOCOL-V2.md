# 比赛客户端 v2：在线、轮次、历史与对时

旧服务端兼容：`online` 未提供时显示「未确认」，不是 0 人。轮次使用本次入房
后实际开局的序号；未开局就取消的倒计时不会计数。入房后会缓存已观测的成绩，
旧服务器没有历史 API，因此跨设备或重入房的历史必须由服务器提供。

## 可选服务器能力

服务端 `GET /api/rooms/:code/state` 在原有字段之外可提供：

| 字段 | 语义 |
| --- | --- |
| `round` | 内部重置/比赛代际编号，现有字段，不能当作展示轮次 |
| `roundNumber` | 从 1 开始的真实比赛轮次；等待时为下一轮 |
| `heartbeatIntervalMs` | 例如 4000，服务端显式提供后客户端才使用新心跳接口 |
| `historyAvailable` | true 时历史页请求 state?includeHistory=1 |
| `scoreRoundGuard` | true 时 ready 携带 round，score 携带 round、startAt |
| `players[].online` | true/false 为已确认的连接状态，未知时 null 或省略 |

心跳请求：`POST /api/rooms/:code/heartbeat`，以 JSON 提交现有 playerId/token、round、
phase、receivedBytes、totalBytes。服务器应校验房间及玩家凭据，记录最后心跳，并在
离开/过期时标记离线。客户端在游玩时也有低频后台心跳；旧服务端不会收到此请求。

phase 包括 waiting、downloading、importing、download_failed、ready、playing、
returned、awaiting_confirmation、submitted。心跳仅报告状态，不能替代正式 ready/score。

历史页请求 `GET /api/rooms/:code/state?includeHistory=1`，返回可选 `roundHistory`：
每项含 roundNumber、chartName、status（playing/finished）、players（与现有 PlayerView 相同）。
平时省略该字段，避免在高频状态轮询中反复传输历史。

建议裁判发起统一倒计时后，服务器将 startAt 固定为 serverTime + 12000 ms，
预留约 2 秒传输缓冲，所有客户端在剩余 10 秒时开始数字倒计时。客户端以 RTT 中点估算
服务端时间，使用单调时钟，保持统一 startAt；较晚加入或无法及时收到数据的玩家仍显示
真实剩余时间，不人为延迟开局。服务器需验证分数的 round/startAt，防止将旧轮成绩写入新轮。

以上是可选扩展协议，不代表旧线上服务器已经部署这些能力。
