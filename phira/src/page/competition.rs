//! 比赛模式：加入房间 → 自动下载谱面 → 统一倒计时 → 自动开局 → 自动上报成绩 → 回到房间。
//!
//! 与比赛服务端（`SERVER`）通过 HTTP 通信，轮询房间状态；
//! 游玩时页面不再 update，因此不会有额外网络开销。

use crate::{
    get_data, get_data_mut, save_data,
    page::{ChartItem, NextPage, Page, SharedState},
    scene::import_chart,
};
use anyhow::{anyhow, Result};
use inputbox::InputBox;
use macroquad::prelude::*;
use once_cell::sync::Lazy;
use prpr::{
    ext::{semi_black, semi_white},
    judge::PlayResult,
    scene::{request_input, take_input},
    task::Task,
    ui::Ui,
};
use serde::Deserialize;
use std::cell::RefCell;

/// 比赛联机服务器地址
pub const SERVER: &str = "http://114.55.13.23:3000";

/// 全局复用的 HTTP 客户端（避免每次请求重建连接池 / 初始化 TLS）
pub static CLIENT: Lazy<reqwest::Client> = Lazy::new(|| {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .unwrap_or_default()
});

pub struct PendingPlay {
    pub chart: ChartItem,
    pub local_path: String,
}

/// 一局的完整成绩
#[derive(Clone, Debug, Default)]
pub struct PlayScore {
    pub acc: f64,
    pub score: f64,
    pub max_combo: f64,
    pub perfect: f64,
    pub good: f64,
    pub bad: f64,
    pub miss: f64,
    pub std: f64,
}

struct CompContext {
    code: String,
    player_id: String,
    token: String,
}

thread_local! {
    /// 待启动的谱面，由 MainScene 消费
    static PENDING_PLAY: RefCell<Option<PendingPlay>> = RefCell::default();
    /// 比赛上下文（房间码 / 玩家凭据）
    static CONTEXT: RefCell<Option<CompContext>> = RefCell::default();
    /// 待上报的成绩（由 SongScene 结算后写入）
    static PENDING_SCORE: RefCell<Option<PlayScore>> = RefCell::default();
}

pub fn take_pending() -> Option<PendingPlay> {
    PENDING_PLAY.with(|it| it.borrow_mut().take())
}

/// SongScene 结算时调用：把完整成绩交给比赛页上报。
/// 只有拿到本局真实判定数据（`play`）才上报；中途退出等情况宁可不上报，
/// 也不能拿本地历史最佳记录冒充本局成绩。
pub fn on_play_finished(play: Option<PlayResult>, _simple: Option<prpr::scene::SimpleRecord>) {
    let Some(play) = play else {
        return;
    };
    let score = PlayScore {
        acc: play.accuracy * 100.,
        score: play.score as f64,
        max_combo: play.max_combo as f64,
        perfect: play.counts[0] as f64,
        good: play.counts[1] as f64,
        bad: play.counts[2] as f64,
        miss: play.counts[3] as f64,
        std: play.std as f64 * 1000.,
    };
    PENDING_SCORE.with(|it| *it.borrow_mut() = Some(score));
}

// ---------------------------------------------------------------- 数据模型

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RoomChart {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub id: serde_json::Value,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub charter: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
}

impl RoomChart {
    /// 谱面唯一标识，用于判断裁判是否换了谱
    fn key(&self) -> String {
        let id = match &self.id {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        if !id.is_empty() {
            format!("{}:{}", self.source, id)
        } else {
            format!("{}:{}", self.source, self.download_url.clone().unwrap_or_default())
        }
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlayerView {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub downloaded: bool,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub submitted: bool,
    #[serde(default)]
    pub acc: Option<f64>,
    #[serde(default)]
    pub score: Option<f64>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RoomView {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub round: i64,
    #[serde(default)]
    pub chart: Option<RoomChart>,
    #[serde(default)]
    pub start_at: f64,
    #[serde(default)]
    pub server_time: f64,
    #[serde(default)]
    pub players: Vec<PlayerView>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct JoinResp {
    #[serde(default)]
    player_id: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    room: Option<RoomView>,
}

enum NetMsg {
    Joined(JoinResp),
    State(RoomView),
    Downloaded(String, String),
    Failed(String),
}

// ---------------------------------------------------------------- 页面

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Join,
    Lobby,
}

pub struct CompetitionPage {
    stage: Stage,
    code: String,
    nick: String,
    player_id: String,
    token: String,
    room: Option<RoomView>,

    task: Option<Task<Result<NetMsg>>>,
    /// 谱面下载任务（与轮询分开，下载过程中仍能感知裁判操作）
    dl_task: Option<Task<Result<NetMsg>>>,
    poll_timer: f32,
    last_rt: f32,
    /// 上一次处理的房间轮次（用于识别「裁判重置」）
    last_round: i64,

    /// 服务器时间 - 本地时间（毫秒），取多次采样中的最小值以减小网络抖动
    offset: Option<f64>,

    /// 当前已就绪的谱面 key 与本地路径
    ready_key: String,
    ready_path: Option<String>,
    /// 正在下载的谱面 key
    downloading_key: String,
    /// 自动下载失败过的谱面 key（避免无限重试）
    failed_key: String,
    progress: Option<f32>,

    /// 已发起开局的轮次
    started_round: i64,
    /// 已上报成绩的轮次
    submitted_round: i64,
    /// 需要在服务器上重新确认就绪
    need_ready: bool,
    /// 上次发送 ready 的时间（节流）
    last_ready_ms: f64,
    /// 上次尝试开局的时刻（节流）
    last_start_try_ms: f64,

    msg: String,
    msg_time: f32,

    btn_back: Rect,
    btn_join: Rect,
    btn_code: Rect,
    btn_nick: Rect,
    btn_download: Rect,
    hit_back: bool,
    hit_join: bool,
    hit_code: bool,
    hit_nick: bool,
    hit_download: bool,
}

impl CompetitionPage {
    pub fn new() -> Self {
        Self {
            stage: Stage::Join,
            code: String::new(),
            nick: get_data().me.as_ref().map(|it| it.name.clone()).unwrap_or_default(),
            player_id: String::new(),
            token: String::new(),
            room: None,
            task: None,
            dl_task: None,
            poll_timer: 0.,
            last_rt: f32::NAN,
            last_round: -1,
            offset: None,
            ready_key: String::new(),
            ready_path: None,
            downloading_key: String::new(),
            failed_key: String::new(),
            progress: None,
            started_round: -1,
            submitted_round: -1,
            need_ready: false,
            last_ready_ms: 0.,
            last_start_try_ms: 0.,
            msg: String::new(),
            msg_time: f32::NAN,
            btn_back: Rect::new(0., 0., 0., 0.),
            btn_join: Rect::new(0., 0., 0., 0.),
            btn_code: Rect::new(0., 0., 0., 0.),
            btn_nick: Rect::new(0., 0., 0., 0.),
            btn_download: Rect::new(0., 0., 0., 0.),
            hit_back: false,
            hit_join: false,
            hit_code: false,
            hit_nick: false,
            hit_download: false,
        }
    }

    fn set_msg(&mut self, s: impl Into<String>) {
        self.msg = s.into();
        self.msg_time = 0.;
    }

    fn local_now_ms() -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.)
    }

    fn sync_offset(&mut self, server_time: f64) {
        if server_time <= 0. {
            return;
        }
        let sample = server_time - Self::local_now_ms();
        // 网络往返只会让 serverTime 显得更晚，取最小值最接近真实偏移
        self.offset = Some(match self.offset {
            Some(old) if old <= sample => old,
            _ => sample,
        });
    }

    fn remaining_ms(&self) -> f64 {
        if self.offset.is_none() {
            // 还没完成对时，绝不提前开局
            return f64::INFINITY;
        }
        if let (Some(room), Some(offset)) = (&self.room, self.offset) {
            if room.start_at > 0. {
                return room.start_at - (Self::local_now_ms() + offset);
            }
        }
        0.
    }

    fn my_player(&self) -> Option<&PlayerView> {
        let room = self.room.as_ref()?;
        room.players.iter().find(|it| it.id == self.player_id)
    }

    fn chart_key(&self) -> String {
        self.room
            .as_ref()
            .and_then(|it| it.chart.as_ref())
            .map(|it| it.key())
            .unwrap_or_default()
    }

    fn start_join(&mut self) {
        let code = self.code.trim().to_uppercase();
        let nick = self.nick.trim().to_owned();
        if code.len() != 6 {
            self.set_msg("房间码是 6 位");
            return;
        }
        if nick.is_empty() {
            self.set_msg("请输入昵称");
            return;
        }
        self.code = code;
        self.nick = nick.clone();
        let url = format!("{}/api/rooms/{}/join", SERVER, self.code);
        self.task = Some(Task::new(async move {
            let resp = CLIENT
                .post(&url)
                .json(&serde_json::json!({ "name": nick }))
                .send()
                .await
                .map_err(|e| anyhow!("网络错误: {e}"))?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                let msg = serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
                    .unwrap_or_else(|| format!("加入失败 ({status})"));
                return Ok(NetMsg::Failed(msg));
            }
            let resp: JoinResp = serde_json::from_str(&text).map_err(|e| anyhow!("解析失败: {e}"))?;
            Ok(NetMsg::Joined(resp))
        }));
        self.set_msg("正在加入…");
    }

    fn start_poll(&mut self) {
        if self.player_id.is_empty() {
            return;
        }
        let url = format!("{}/api/rooms/{}/state", SERVER, self.code);
        self.task = Some(Task::new(async move {
            let resp = CLIENT.get(&url).send().await.map_err(|e| anyhow!("网络错误: {e}"))?;
            let room: RoomView = resp.json().await.map_err(|e| anyhow!("解析失败: {e}"))?;
            Ok(NetMsg::State(room))
        }));
    }

    /// 通知服务器自己已就绪
    fn push_ready(&mut self, ready: bool) {
        let (code, player_id, token) = (self.code.clone(), self.player_id.clone(), self.token.clone());
        if player_id.is_empty() {
            return;
        }
        self.need_ready = false;
        Task::new(async move {
            let _ = CLIENT
                .post(format!("{SERVER}/api/rooms/{code}/ready"))
                .json(&serde_json::json!({
                    "playerId": player_id,
                    "token": token,
                    "ready": ready,
                    "downloaded": ready,
                }))
                .send()
                .await;
        });
    }

    /// 自动下载当前选中的谱面
    fn start_download(&mut self, key: String) {
        let Some(room) = &self.room else { return };
        let Some(chart) = &room.chart else { return };
        let Some(url) = chart.download_url.clone() else {
            self.set_msg("谱面没有下载地址");
            return;
        };
        let player_id = self.player_id.clone();
        let token = self.token.clone();
        let code = self.code.clone();
        self.downloading_key = key.clone();
        self.progress = Some(0.);
        self.dl_task = Some(Task::new(async move {
            let bytes = CLIENT
                .get(&url)
                .send()
                .await
                .map_err(|e| anyhow!("下载失败: {e}"))?
                .bytes()
                .await
                .map_err(|e| anyhow!("下载失败: {e}"))?;
            let dir = crate::dir::cache()?;
            let path = format!("{dir}/competition-chart.zip");
            std::fs::write(&path, &bytes)?;
            let file = std::fs::File::open(&path)?;
            let (local, _warnings) = import_chart(file).await?;
            let local_path = local.local_path.clone();

            // 避免重复导入同一张谱面
            let mut data = get_data_mut();
            if !data.charts.iter().any(|it| it.local_path == local_path) {
                data.charts.push(local);
            }
            drop(data);
            save_data()?;

            // 标记就绪
            let _ = CLIENT
                .post(format!("{SERVER}/api/rooms/{code}/ready"))
                .json(&serde_json::json!({
                    "playerId": player_id,
                    "token": token,
                    "ready": true,
                    "downloaded": true
                }))
                .send()
                .await;

            Ok(NetMsg::Downloaded(key, local_path))
        }));
        self.set_msg("正在下载谱面…");
    }

    /// 上报成绩（每轮一次）
    fn submit_score(&mut self, score: PlayScore) {
        let round = self.room.as_ref().map(|it| it.round).unwrap_or(0);
        if self.submitted_round == round && round >= 0 {
            return;
        }
        if self.player_id.is_empty() {
            return;
        }
        self.submitted_round = round;
        let (code, player_id, token) = (self.code.clone(), self.player_id.clone(), self.token.clone());
        self.set_msg("正在上报成绩…");
        Task::new(async move {
            let _ = CLIENT
                .post(format!("{SERVER}/api/rooms/{code}/score"))
                .json(&serde_json::json!({
                    "playerId": player_id,
                    "token": token,
                    "acc": score.acc,
                    "score": score.score,
                    "maxCombo": score.max_combo,
                    "perfect": score.perfect,
                    "good": score.good,
                    "bad": score.bad,
                    "miss": score.miss,
                    "std": score.std,
                }))
                .send()
                .await;
        });
    }

    /// 退出房间（不阻塞界面：Task 用全局 tokio 任务，页面销毁后也会执行）
    fn leave(&mut self) {
        let (code, player_id, token) = (self.code.clone(), self.player_id.clone(), self.token.clone());
        if !player_id.is_empty() {
            Task::new(async move {
                let _ = CLIENT
                    .post(format!("{SERVER}/api/rooms/{code}/leave"))
                    .json(&serde_json::json!({ "playerId": player_id, "token": token }))
                    .send()
                    .await;
            });
        }
        CONTEXT.with(|it| *it.borrow_mut() = None);
        PENDING_SCORE.with(|it| *it.borrow_mut() = None);
        self.task = None;
        self.dl_task = None;
        self.last_round = -1;
        self.player_id.clear();
        self.token.clear();
        self.room = None;
        self.stage = Stage::Join;
        self.ready_path = None;
        self.ready_key.clear();
        self.downloading_key.clear();
        self.failed_key.clear();
        self.progress = None;
        self.started_round = -1;
        self.submitted_round = -1;
        self.offset = None;
    }

    fn handle_state(&mut self, mut room: RoomView) {
        self.sync_offset(room.server_time);

        let new_key = room.chart.as_ref().map(|it| it.key()).unwrap_or_default();

        // 1. 裁判换谱：本地旧谱作废，回到「待下载」
        if !new_key.is_empty() {
            if self.ready_path.is_some() && self.ready_key != new_key {
                self.ready_path = None;
                self.ready_key.clear();
                self.started_round = -1;
                self.submitted_round = -1;
                self.failed_key.clear();
            }
            // 正在下载的谱面已过期 → 取消，避免把旧谱标成就绪
            if !self.downloading_key.is_empty() && self.downloading_key != new_key {
                self.dl_task = None;
                self.downloading_key.clear();
                self.progress = None;
            }
        }

        // 2. 裁判重置（同一张谱，但轮次前进且回到 waiting）：本地也回到「待下载」，
        //    让玩家端重新走一遍下载 → 就绪，避免出现「裁判已重置、玩家还显示就绪」。
        if room.status == "waiting" && room.round != self.last_round {
            if self.ready_path.is_some() {
                self.ready_path = None;
                self.ready_key.clear();
                self.failed_key.clear();
            }
            self.started_round = -1;
            self.submitted_round = -1;
            self.last_round = room.round;
        } else if room.round != self.last_round && room.status != "waiting" {
            self.last_round = room.round;
        }

        // 3. 服务器把我标记为未就绪，但本地谱面确实还在（掉线重连等）→ 补发一次就绪
        let me = room.players.iter().find(|it| it.id == self.player_id).cloned();
        if let Some(me) = me {
            let now = Self::local_now_ms();
            if !me.ready && self.ready_path.is_some() && self.downloading_key.is_empty() && now - self.last_ready_ms > 2000. {
                self.need_ready = true;
                self.last_ready_ms = now;
            }
        }

        // 4. 房间回到 waiting → 允许下一轮开局
        if room.status == "waiting" && self.started_round >= 0 {
            self.started_round = -1;
        }

        room.code = if room.code.is_empty() { self.code.clone() } else { room.code };
        self.room = Some(room);
    }

    /// 统一处理网络任务结果
    fn handle_net(&mut self, result: Result<NetMsg>) {
        match result {
            Ok(NetMsg::Joined(resp)) => {
                if resp.player_id.is_empty() {
                    self.set_msg("加入失败：服务器返回为空");
                } else {
                    self.player_id = resp.player_id;
                    self.token = resp.token;
                    self.stage = Stage::Lobby;
                    self.set_msg("已加入房间");
                    CONTEXT.with(|it| {
                        *it.borrow_mut() = Some(CompContext {
                            code: self.code.clone(),
                            player_id: self.player_id.clone(),
                            token: self.token.clone(),
                        });
                    });
                    if let Some(room) = resp.room {
                        self.handle_state(room);
                    }
                }
            }
            Ok(NetMsg::State(room)) => {
                if !room.code.is_empty() {
                    self.handle_state(room);
                }
            }
            Ok(NetMsg::Downloaded(key, path)) => {
                self.progress = None;
                self.downloading_key.clear();
                self.ready_key = key;
                self.ready_path = Some(path);
                self.set_msg("谱面已就绪");
            }
            Ok(NetMsg::Failed(msg)) => {
                self.progress = None;
                if !self.downloading_key.is_empty() {
                    self.failed_key = self.downloading_key.clone();
                    self.downloading_key.clear();
                } else {
                    self.failed_key = self.chart_key();
                }
                self.set_msg(msg);
            }
            Err(err) => {
                self.progress = None;
                if !self.downloading_key.is_empty() {
                    self.failed_key = self.downloading_key.clone();
                    self.downloading_key.clear();
                }
                self.set_msg(format!("{err:#}"));
            }
        }
    }

    fn try_start_play(&mut self, s: &mut SharedState) -> bool {
        let Some(path) = self.ready_path.clone() else {
            return false;
        };
        let chart = s
            .charts_local
            .iter()
            .find(|it| it.local_path.as_deref() == Some(path.as_str()))
            .cloned()
            .or_else(|| {
                crate::page::load_local()
                    .into_iter()
                    .find(|it| it.local_path.as_deref() == Some(path.as_str()))
            });
        let Some(chart) = chart else {
            return false;
        };
        PENDING_PLAY.with(|it| {
            *it.borrow_mut() = Some(PendingPlay {
                chart,
                local_path: path,
            });
        });
        true
    }
}

fn hit_rect(r: Rect, p: Vec2) -> bool {
    p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h
}

impl Page for CompetitionPage {
    fn label(&self) -> std::borrow::Cow<'static, str> {
        "比赛".into()
    }

    fn on_back_pressed(&mut self, _s: &mut SharedState) -> bool {
        // 返回即退出房间，避免下次同名加入被占用
        self.leave();
        false
    }

    fn update(&mut self, s: &mut SharedState) -> Result<()> {
        let dt = if self.last_rt.is_nan() { 0. } else { (s.rt - self.last_rt).max(0.) };
        self.last_rt = s.rt;

        // 处理网络任务结果（轮询 / 下载各占一个槽位，互不阻塞）
        let net = self.task.as_mut().and_then(|t| t.take());
        if let Some(result) = net {
            self.task = None;
            self.handle_net(result);
        }
        let dl = self.dl_task.as_mut().and_then(|t| t.take());
        if let Some(result) = dl {
            self.dl_task = None;
            self.handle_net(result);
        }

        if self.stage != Stage::Lobby {
            // 加入界面的提示消息计时
            if !self.msg_time.is_nan() {
                self.msg_time += dt;
                if self.msg_time > 4. {
                    self.msg_time = f32::NAN;
                    self.msg.clear();
                }
            }
            return Ok(());
        }

        // 有谱面但本地还没下好 → 自动下载（失败过的谱面不自动重试）
        let key = self.chart_key();
        if !key.is_empty()
            && self.ready_path.is_none()
            && self.dl_task.is_none()
            && self.downloading_key.is_empty()
            && self.failed_key != key
        {
            self.start_download(key);
        }

        // 被裁判重置后重新确认就绪
        if self.need_ready {
            let ready = self.ready_path.is_some();
            self.push_ready(ready);
        }

        // 轮询（0.8s 一次；游玩时本页不 update，自然停止轮询）
        if self.task.is_none() {
            self.poll_timer += dt;
            if self.poll_timer > 0.8 {
                self.poll_timer = 0.;
                self.start_poll();
            }
        }

        // 成绩上报
        let pending = PENDING_SCORE.with(|it| it.borrow_mut().take());
        if let Some(score) = pending {
            self.submit_score(score);
        }

        // 倒计时结束 / 服务器已开局 → 自动进入游玩（无需玩家再点一次）
        if let Some(room) = &self.room {
            let round = room.round;
            let should_start = match room.status.as_str() {
                "playing" => true,
                "countdown" => self.remaining_ms() <= 0.,
                _ => false,
            };
            if should_start && self.started_round != round && self.ready_path.is_some() {
                let now = Self::local_now_ms();
                if now - self.last_start_try_ms > 1000. {
                    self.last_start_try_ms = now;
                    if self.try_start_play(s) {
                        self.started_round = round;
                    } else {
                        self.set_msg("谱面读取失败，正在重试…");
                    }
                }
            }
        }

        if !self.msg_time.is_nan() {
            self.msg_time += dt;
            if self.msg_time > 4. {
                self.msg_time = f32::NAN;
                self.msg.clear();
            }
        }
        Ok(())
    }

    fn touch(&mut self, touch: &Touch, _s: &mut SharedState) -> Result<bool> {
        if touch.phase != TouchPhase::Started {
            return Ok(false);
        }
        let p = touch.position;
        if self.hit_code && hit_rect(self.btn_code, p) {
            request_input("comp_code", InputBox::new().default_text(&self.code));
            return Ok(true);
        }
        if self.hit_nick && hit_rect(self.btn_nick, p) {
            request_input("comp_nick", InputBox::new().default_text(&self.nick));
            return Ok(true);
        }
        if self.hit_join && hit_rect(self.btn_join, p) && self.stage == Stage::Join {
            self.start_join();
            return Ok(true);
        }
        if self.hit_download && hit_rect(self.btn_download, p) {
            let key = self.chart_key();
            if !key.is_empty() && self.downloading_key.is_empty() {
                self.failed_key.clear();
                self.start_download(key);
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn render(&mut self, ui: &mut Ui, s: &mut SharedState) -> Result<()> {
        if let Some((id, text)) = take_input() {
            match id.as_str() {
                "comp_code" => self.code = text.trim().to_uppercase(),
                "comp_nick" => self.nick = text.trim().to_owned(),
                _ => {}
            }
        }

        let top = ui.top;
        let h = top * 2.0;
        let y0 = -top;

        ui.fill_rect(ui.screen_rect(), Color::new(0.05, 0.07, 0.1, 1.));

        ui.text("Phira 比赛")
            .pos(0., y0 + h * 0.08)
            .anchor(0.5, 0.5)
            .size(0.85)
            .color(WHITE)
            .draw();

        if self.stage == Stage::Join {
            ui.text("输入房间码加入比赛")
                .pos(0., y0 + h * 0.15)
                .anchor(0.5, 0.5)
                .size(0.42)
                .color(semi_white(0.6))
                .draw();

            let r = Rect::new(-0.7, y0 + h * 0.26, 1.4, 0.2);
            self.btn_code = r;
            ui.fill_rect(r, semi_white(0.08));
            ui.text(if self.code.is_empty() { "点击输入房间码".to_owned() } else { self.code.clone() })
                .pos(0., r.y + r.h / 2.)
                .anchor(0.5, 0.5)
                .size(if self.code.is_empty() { 0.42 } else { 0.85 })
                .color(if self.code.is_empty() { semi_white(0.35) } else { WHITE })
                .draw();
            self.hit_code = true;

            let r = Rect::new(-0.7, y0 + h * 0.46, 1.4, 0.16);
            self.btn_nick = r;
            ui.fill_rect(r, semi_white(0.08));
            ui.text(if self.nick.is_empty() { "点击输入昵称".to_owned() } else { self.nick.clone() })
                .pos(0., r.y + r.h / 2.)
                .anchor(0.5, 0.5)
                .size(0.45)
                .color(if self.nick.is_empty() { semi_white(0.35) } else { WHITE })
                .draw();
            self.hit_nick = true;

            let r = Rect::new(-0.55, y0 + h * 0.64, 1.1, 0.17);
            self.btn_join = r;
            ui.fill_rect(r, Color::new(0.12, 0.43, 0.92, 1.));
            ui.text("加入房间")
                .pos(0., r.y + r.h / 2.)
                .anchor(0.5, 0.5)
                .size(0.5)
                .color(WHITE)
                .draw();
            self.hit_join = true;
        } else {
            self.hit_join = false;
            self.hit_code = false;
            self.hit_nick = false;

            ui.text(format!("房间 {}", self.code))
                .pos(0., y0 + h * 0.15)
                .anchor(0.5, 0.5)
                .size(0.62)
                .color(Color::new(0.35, 0.65, 1., 1.))
                .draw();

            let (status_text, chart_text) = match &self.room {
                Some(room) => {
                    let st = match room.status.as_str() {
                        "waiting" => "等待裁判开始",
                        "countdown" => "即将开始",
                        "playing" => "比赛中",
                        "finished" => "本轮已结束",
                        other => other,
                    };
                    let chart = room
                        .chart
                        .as_ref()
                        .map(|c| format!("{} {}", c.name, c.level.clone().unwrap_or_default()))
                        .unwrap_or_else(|| "裁判尚未选谱".to_owned());
                    (st.to_owned(), chart)
                }
                None => ("连接中".to_owned(), "-".to_owned()),
            };

            ui.text(status_text)
                .pos(0., y0 + h * 0.21)
                .anchor(0.5, 0.5)
                .size(0.42)
                .color(semi_white(0.65))
                .draw();
            ui.text(chart_text)
                .pos(0., y0 + h * 0.26)
                .anchor(0.5, 0.5)
                .size(0.4)
                .color(semi_white(0.9))
                .draw();

            // 下载状态
            let mut y = y0 + h * 0.33;
            if self.progress.is_some() || !self.downloading_key.is_empty() {
                ui.text("正在下载谱面…")
                    .pos(0., y)
                    .anchor(0.5, 0.5)
                    .size(0.4)
                    .color(Color::new(0.35, 0.65, 1., 1.))
                    .draw();
                y += h * 0.05;
            } else if self.ready_path.is_some() {
                ui.text("谱面已就绪")
                    .pos(0., y)
                    .anchor(0.5, 0.5)
                    .size(0.4)
                    .color(Color::new(0.25, 0.73, 0.31, 1.))
                    .draw();
                y += h * 0.05;
            } else if self.failed_key == self.chart_key() && !self.failed_key.is_empty() {
                ui.text("下载失败")
                    .pos(0., y)
                    .anchor(0.5, 0.5)
                    .size(0.4)
                    .color(Color::new(0.9, 0.4, 0.35, 1.))
                    .draw();
                y += h * 0.05;
            }

            // 手动下载按钮：没有本地谱面时可点（自动下载失败 / 已取消时兜底）
            if self.ready_path.is_none() && self.downloading_key.is_empty() && !self.chart_key().is_empty() {
                let r = Rect::new(-0.42, y, 0.84, 0.14);
                self.btn_download = r;
                ui.fill_rect(r, Color::new(0.12, 0.43, 0.92, 1.));
                ui.text(if self.failed_key == self.chart_key() { "重新下载" } else { "下载谱面" })
                    .pos(0., r.y + r.h / 2.)
                    .anchor(0.5, 0.5)
                    .size(0.42)
                    .color(WHITE)
                    .draw();
                self.hit_download = true;
                y += 0.2;
            } else {
                self.hit_download = false;
            }

            // 倒计时
            if let Some(room) = &self.room {
                if room.status == "countdown" {
                    let left = self.remaining_ms();
                    if left.is_finite() && left > 0. {
                        ui.text(format!("{}", (left / 1000.).ceil() as i64))
                            .pos(0., y0 + h * 0.44)
                            .anchor(0.5, 0.5)
                            .size(1.2)
                            .color(Color::new(0.35, 0.65, 1., 1.))
                            .draw();
                    }
                }
            }

            // 玩家列表
            if let Some(room) = &self.room {
                let mut py = y0 + h * 0.62;
                for p in room.players.iter().take(8) {
                    let mark = if p.submitted {
                        p.acc.map(|a| format!("{a:.2}%")).unwrap_or_else(|| "已提交".to_owned())
                    } else if p.ready {
                        "就绪".to_owned()
                    } else {
                        "未就绪".to_owned()
                    };
                    let is_me = p.id == self.player_id;
                    ui.text(format!("{}  {}", p.name, mark))
                        .pos(-0.6, py)
                        .anchor(0., 0.5)
                        .size(0.36)
                        .color(if is_me {
                            Color::new(0.4, 0.7, 1., 1.)
                        } else if p.ready {
                            semi_white(0.9)
                        } else {
                            semi_white(0.5)
                        })
                        .draw();
                    py += 0.11;
                }
            }
        }

        if !self.msg.is_empty() {
            ui.text(self.msg.clone())
                .pos(0., top - 0.3)
                .anchor(0.5, 0.5)
                .size(0.38)
                .color(semi_white(0.8))
                .draw();
        }

        let _ = (self.hit_back, self.btn_back);
        Ok(())
    }

    fn next_page(&mut self) -> NextPage {
        NextPage::None
    }
}
