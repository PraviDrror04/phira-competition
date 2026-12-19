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
    ext::RectExt,
    judge::PlayResult,
    scene::{request_input, take_input},
    task::Task,
    ui::Ui,
};
use serde::Deserialize;
use std::{
    cell::RefCell,
    io::{Seek, Write},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
};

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

#[derive(Default)]
struct DownloadProgress {
    received: AtomicU64,
    total: AtomicU64,
    importing: AtomicBool,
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
    progress: Option<Arc<DownloadProgress>>,
    last_state_rt: Option<f32>,
    poll_failed: bool,
    roster_page: usize,
    roster_pages: usize,
    btn_prev: Rect,
    btn_next: Rect,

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

    btn_join: Rect,
    btn_code: Rect,
    btn_nick: Rect,
    btn_download: Rect,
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
            last_state_rt: None,
            poll_failed: false,
            roster_page: 0,
            roster_pages: 1,
            btn_prev: Rect::default(),
            btn_next: Rect::default(),
            started_round: -1,
            submitted_round: -1,
            need_ready: false,
            last_ready_ms: 0.,
            last_start_try_ms: 0.,
            msg: String::new(),
            msg_time: f32::NAN,
            btn_join: Rect::new(0., 0., 0., 0.),
            btn_code: Rect::new(0., 0., 0., 0.),
            btn_nick: Rect::new(0., 0., 0., 0.),
            btn_download: Rect::new(0., 0., 0., 0.),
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
        if self.task.is_some() {
            return;
        }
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
            let resp = CLIENT
                .get(&url)
                .send()
                .await
                .map_err(|e| anyhow!("网络错误: {e}"))?
                .error_for_status()?;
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
        if self.dl_task.is_some() {
            return;
        }
        let Some(room) = &self.room else { return };
        let Some(chart) = &room.chart else { return };
        let Some(url) = chart.download_url.clone() else {
            self.failed_key = key;
            self.set_msg("谱面没有下载地址，请联系裁判");
            return;
        };
        let progress = Arc::new(DownloadProgress::default());
        self.downloading_key = key.clone();
        self.progress = Some(Arc::clone(&progress));
        self.dl_task = Some(Task::new(async move {
            let mut response = CLIENT
                .get(&url)
                .send()
                .await
                .map_err(|e| anyhow!("下载失败: {e}"))?
                .error_for_status()?;
            progress.total.store(response.content_length().unwrap_or(0), Ordering::Relaxed);
            // 每个下载使用独立的临时文件，换谱时旧任务不会覆盖新任务的文件。
            let mut file = tempfile::tempfile_in(crate::dir::cache()?)?;
            while let Some(chunk) = response.chunk().await? {
                file.write_all(&chunk)?;
                progress.received.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            }
            file.rewind()?;
            progress.importing.store(true, Ordering::Relaxed);
            let (local, _warnings) = import_chart(file).await?;
            let local_path = local.local_path.clone();
            let mut data = get_data_mut();
            if !data.charts.iter().any(|it| it.local_path == local_path) {
                data.charts.push(local);
            }
            drop(data);
            save_data()?;
            // 只有页面确认仍为当前谱面后，才向服务端发出 ready。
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
        self.last_state_rt = None;
        self.poll_failed = false;
        self.roster_page = 0;
        self.roster_pages = 1;
        self.need_ready = false;
        self.last_ready_ms = 0.;
        self.last_start_try_ms = 0.;
        self.poll_timer = 0.;
    }

    fn handle_state(&mut self, mut room: RoomView) {
        self.sync_offset(room.server_time);
        self.last_state_rt = Some(self.last_rt);
        self.poll_failed = false;

        let new_key = room.chart.as_ref().map(|it| it.key()).unwrap_or_default();

        // 1. 裁判换谱：本地旧谱作废，回到「待下载」
        {
            if new_key.is_empty() {
                self.failed_key.clear();
            }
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
    fn handle_net(&mut self, result: Result<NetMsg>, download: bool) {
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
                self.handle_state(room);
            }
            Ok(NetMsg::Downloaded(key, path)) => {
                self.progress = None;
                self.downloading_key.clear();
                if !key.is_empty() && key == self.chart_key() {
                    self.ready_key = key;
                    self.ready_path = Some(path);
                    self.need_ready = true;
                    self.set_msg("谱面已下载，正在确认就绪");
                }
            }
            Ok(NetMsg::Failed(msg)) => self.handle_error(msg, download),
            Err(err) => self.handle_error(format!("{err:#}"), download),
        }
    }

    fn handle_error(&mut self, msg: String, download: bool) {
        if download {
            self.progress = None;
            self.failed_key = std::mem::take(&mut self.downloading_key);
        } else if self.stage == Stage::Lobby {
            self.poll_failed = true;
        }
        self.set_msg(msg);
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
            self.handle_net(result, false);
        }
        let dl = self.dl_task.as_mut().and_then(|t| t.take());
        if let Some(result) = dl {
            self.dl_task = None;
            self.handle_net(result, true);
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
        if self.stage == Stage::Lobby && self.roster_pages > 1 {
            if self.roster_page > 0 && hit_rect(self.btn_prev, p) {
                self.roster_page -= 1;
                return Ok(true);
            }
            if self.roster_page + 1 < self.roster_pages && hit_rect(self.btn_next, p) {
                self.roster_page += 1;
                return Ok(true);
            }
        }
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
            if !key.is_empty() && self.downloading_key.is_empty() && self.dl_task.is_none() {
                self.failed_key.clear();
                self.start_download(key);
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn render(&mut self, ui: &mut Ui, _s: &mut SharedState) -> Result<()> {
        if let Some((id, text)) = take_input() {
            match id.as_str() {
                "comp_code" => self.code = text.trim().to_uppercase(),
                "comp_nick" => self.nick = text.trim().to_owned(),
                _ => {}
            }
        }

        let top = ui.top;
        let body = Rect::new(-0.94, -top + 0.155, 1.88, (2. * top - 0.235).max(0.30));
        let scale = (body.h / 0.78).clamp(0.60, 1.15);
        ui.fill_rect(ui.screen_rect(), BG);
        // 保留 MainScene 原有标题、返回键和安全边距。
        ui.fill_rect(Rect::new(-0.94, body.y - 0.022, 1.88, 0.003), BORDER);
        self.hit_join = false;
        self.hit_code = false;
        self.hit_nick = false;
        self.hit_download = false;
        if self.stage == Stage::Join {
            self.render_join(ui, body, scale);
        } else {
            self.render_lobby(ui, body, scale);
        }
        if !self.msg.is_empty() {
            text_left(ui, &self.msg, -0.91, top - 0.043, 0.36 * scale, MUTED, 1.79);
        }
        Ok(())
    }

    fn next_page(&mut self) -> NextPage {
        NextPage::None
    }
}

const BG: Color = Color { r: 0.035, g: 0.055, b: 0.085, a: 1. };
const PANEL: Color = Color { r: 0.075, g: 0.108, b: 0.155, a: 1. };
const INNER: Color = Color { r: 0.047, g: 0.071, b: 0.107, a: 1. };
const BORDER: Color = Color { r: 0.14, g: 0.20, b: 0.27, a: 1. };
const MUTED: Color = Color { r: 0.60, g: 0.69, b: 0.78, a: 1. };
const ACCENT: Color = Color { r: 0.27, g: 0.79, b: 0.92, a: 1. };
const GREEN: Color = Color { r: 0.39, g: 0.87, b: 0.68, a: 1. };
const AMBER: Color = Color { r: 1., g: 0.74, b: 0.37, a: 1. };
const RED: Color = Color { r: 1., g: 0.44, b: 0.47, a: 1. };

fn rounded(ui: &mut Ui, r: Rect, color: Color) {
    let radius = (r.h * 0.25).min(0.022).min(r.w * 0.25);
    ui.fill_path(&r.rounded(radius), color);
}

fn text_left(ui: &mut Ui, text: &str, x: f32, y: f32, size: f32, color: Color, width: f32) {
    ui.text(text)
        .pos(x, y)
        .anchor(0., 0.5)
        .no_baseline()
        .size(size)
        .max_width(width.max(0.01))
        .color(color)
        .draw();
}

fn text_center(ui: &mut Ui, text: &str, r: Rect, size: f32, color: Color) {
    ui.text(text)
        .pos(r.x + r.w * 0.5, r.y + r.h * 0.5)
        .anchor(0.5, 0.5)
        .no_baseline()
        .size(size)
        .max_width((r.w - 0.018).max(0.01))
        .color(color)
        .draw();
}

fn block(r: Rect, from: f32, to: f32, pad: f32) -> Rect {
    Rect::new(r.x + pad, r.y + r.h * from, r.w - 2. * pad, r.h * (to - from))
}

fn player_status(p: &PlayerView) -> (&'static str, Color) {
    if p.submitted {
        ("已提交", GREEN)
    } else if !p.online {
        ("离线", MUTED)
    } else if p.ready {
        ("已就绪", GREEN)
    } else if p.downloaded {
        ("待确认", AMBER)
    } else {
        ("待下载", AMBER)
    }
}

fn roster_order(a: &PlayerView, b: &PlayerView) -> std::cmp::Ordering {
    // 只比较已提交的真实分数；其余选手保持原始顺序。
    b.submitted.cmp(&a.submitted).then_with(|| {
        if a.submitted && b.submitted {
            match (a.score.filter(|v| v.is_finite()), b.score.filter(|v| v.is_finite())) {
                (Some(a), Some(b)) => b.total_cmp(&a),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            }
        } else {
            std::cmp::Ordering::Equal
        }
    })
}

impl CompetitionPage {
    fn render_join(&mut self, ui: &mut Ui, body: Rect, scale: f32) {
        let left = Rect::new(body.x, body.y, 0.75, body.h);
        let right = Rect::new(left.x + left.w + 0.025, body.y, body.w - left.w - 0.025, body.h);
        rounded(ui, left, PANEL);
        rounded(ui, right, PANEL);
        let lx = left.x + 0.045;
        let lw = left.w - 0.09;

        text_left(ui, "现场比赛", lx, left.y + left.h * 0.10, 0.83 * scale, WHITE, lw);
        text_left(ui, "裁判统一控制比赛流程", lx, left.y + left.h * 0.19, 0.44 * scale, MUTED, lw);
        let steps = [
            ("01", "加入房间", "向裁判获取六位房间码"),
            ("02", "等待就绪", "自动下载指定比赛谱面"),
            ("03", "同步开局", "倒计时结束自动进入游玩"),
            ("04", "成绩提交", "结算后返回房间等待下一轮"),
        ];
        for (i, (number, title, detail)) in steps.iter().enumerate() {
            let yy = left.y + left.h * (0.30 + i as f32 * 0.165);
            let badge = Rect::new(lx, yy, 0.085, left.h * 0.105);
            rounded(ui, badge, INNER);
            text_center(ui, number, badge, 0.48 * scale, ACCENT);
            text_left(ui, title, lx + 0.105, yy + left.h * 0.032, 0.51 * scale, WHITE, lw - 0.105);
            text_left(ui, detail, lx + 0.105, yy + left.h * 0.096, 0.38 * scale, MUTED, lw - 0.105);
        }

        let rx = right.x + 0.055;
        let rw = right.w - 0.11;
        let waiting = self.task.is_some();
        text_left(ui, "加入比赛房间", rx, right.y + right.h * 0.105, 0.76 * scale, WHITE, rw);

        text_left(ui, "房间码", rx, right.y + right.h * 0.22, 0.43 * scale, MUTED, rw);
        self.btn_code = block(right, 0.27, 0.43, 0.055);
        rounded(ui, self.btn_code, BORDER);
        let inset = Rect::new(self.btn_code.x + 0.003, self.btn_code.y + 0.003, self.btn_code.w - 0.006, self.btn_code.h - 0.006);
        rounded(ui, inset, INNER);
        text_center(ui, if self.code.is_empty() { "点击输入 6 位房间码" } else { &self.code }, self.btn_code,
            if self.code.is_empty() { 0.47 * scale } else { 0.90 * scale },
            if self.code.is_empty() { MUTED } else { ACCENT });

        text_left(ui, "选手昵称", rx, right.y + right.h * 0.50, 0.43 * scale, MUTED, rw);
        self.btn_nick = block(right, 0.55, 0.69, 0.055);
        rounded(ui, self.btn_nick, INNER);
        text_center(ui, if self.nick.is_empty() { "点击输入昵称" } else { &self.nick }, self.btn_nick,
            0.55 * scale, if self.nick.is_empty() { MUTED } else { WHITE });

        let valid = self.code.trim().len() == 6 && !self.nick.trim().is_empty();
        self.btn_join = block(right, 0.77, 0.91, 0.055);
        rounded(ui, self.btn_join, if valid && !waiting { ACCENT } else { BORDER });
        text_center(ui, if waiting { "正在连接…" } else if valid { "加入房间" } else { "请填写房间码和昵称" },
            self.btn_join, 0.56 * scale, if valid && !waiting { BG } else { MUTED });
        self.hit_code = !waiting;
        self.hit_nick = !waiting;
        self.hit_join = valid && !waiting;
    }

    fn render_lobby(&mut self, ui: &mut Ui, body: Rect, scale: f32) {
        let left = Rect::new(body.x, body.y, 0.85, body.h);
        let right = Rect::new(left.x + left.w + 0.025, body.y, body.w - left.w - 0.025, body.h);
        rounded(ui, left, PANEL);
        rounded(ui, right, PANEL);

        let fresh = !self.poll_failed && self.last_state_rt.is_some_and(|rt| self.last_rt - rt < 5.);
        let (network, network_color) = if fresh { ("已连接", GREEN) } else if self.last_state_rt.is_none() && !self.poll_failed {
            ("连接中", MUTED)
        } else { ("正在重连", AMBER) };
        let network_box = Rect::new(left.x + left.w - 0.29, left.y + left.h * 0.045, 0.25, left.h * 0.09);
        rounded(ui, network_box, INNER);
        text_center(ui, network, network_box, 0.40 * scale, network_color);

        let x = left.x + 0.04;
        let w = left.w - 0.08;
        let row = |fraction: f32| left.y + left.h * fraction;
        text_left(ui, &format!("房间 {}", self.code), x, row(0.09), 0.61 * scale, WHITE, w - 0.28);
        let room = self.room.as_ref();
        let status = room.map_or("", |r| r.status.as_str());
        let (phase, phase_color) = match status {
            "waiting" => ("等待裁判", ACCENT),
            "countdown" => ("比赛即将开始", AMBER),
            "playing" => ("比赛进行中", ACCENT),
            "finished" => ("本轮已结束", GREEN),
            _ => ("等待房间状态", MUTED),
        };

        let stage_box = block(left, 0.16, 0.40, 0.04);
        rounded(ui, stage_box, INNER);
        let countdown = self.remaining_ms();
        let second_line = if status == "countdown" {
            if !fresh || !countdown.is_finite() { "正在同步时间".to_owned() }
            else if countdown > 0. { format!("{:.0} 秒", (countdown / 1000.).ceil()) }
            else { "正在进入比赛".to_owned() }
        } else if let Some(r) = room {
            format!("轮次 {}", r.round)
        } else { "正在同步".to_owned() };
        text_left(ui, phase, stage_box.x + 0.025, row(0.215), 0.44 * scale, phase_color, stage_box.w - 0.05);
        text_left(ui, &second_line, stage_box.x + 0.025, row(0.32),
            if status == "countdown" { 0.98 * scale } else { 0.72 * scale }, WHITE, stage_box.w - 0.05);

        text_left(ui, "本轮谱面", x, row(0.455), 0.42 * scale, MUTED, w);
        let chart = room.and_then(|r| r.chart.as_ref());
        text_left(ui, chart.map_or("裁判尚未选谱", |c| if c.name.is_empty() { "未命名谱面" } else { c.name.as_str() }),
            x, row(0.535), 0.67 * scale, WHITE, w);
        let detail = chart.map(|c| {
            let level = c.level.as_deref().filter(|s| !s.is_empty()).unwrap_or("难度未知");
            let charter = c.charter.as_deref().filter(|s| !s.is_empty()).unwrap_or("谱师未提供");
            format!("{level}  ·  {charter}")
        }).unwrap_or_else(|| "选谱后自动下载".to_owned());
        text_left(ui, &detail, x, row(0.61), 0.39 * scale, MUTED, w);

        let key = self.chart_key();
        let ready = self.ready_path.is_some() && self.ready_key == key && !key.is_empty();
        let failed = !key.is_empty() && self.failed_key == key;
        let download_rect = block(left, 0.66, 0.775, 0.04);
        if let Some(progress) = &self.progress {
            let received = progress.received.load(Ordering::Relaxed);
            let total = progress.total.load(Ordering::Relaxed);
            let importing = progress.importing.load(Ordering::Relaxed);
            let label = if importing {
                "正在导入谱面…".to_owned()
            } else if total > 0 {
                format!("下载中  {:.0}%", (received as f64 / total as f64 * 100.).clamp(0., 100.))
            } else {
                format!("下载中  {:.1} MB", received as f64 / 1_048_576.)
            };
            rounded(ui, download_rect, INNER);
            text_center(ui, &label, download_rect, 0.43 * scale, ACCENT);
            if total > 0 {
                let track = Rect::new(download_rect.x, download_rect.y + download_rect.h - 0.006, download_rect.w, 0.004);
                ui.fill_rect(track, BORDER);
                let fraction = (received as f64 / total as f64).clamp(0., 1.) as f32;
                if fraction > 0. {
                    ui.fill_rect(Rect::new(track.x, track.y, track.w * fraction, track.h), ACCENT);
                }
            }
        } else if !key.is_empty() && !ready && self.dl_task.is_none() {
            self.btn_download = download_rect;
            self.hit_download = true;
            rounded(ui, download_rect, if failed { AMBER } else { ACCENT });
            text_center(ui, if failed { "下载失败 · 重试" } else { "下载比赛谱面" }, download_rect, 0.43 * scale, BG);
        } else {
            rounded(ui, download_rect, INNER);
            text_center(ui, if ready { "本地谱面已就绪" } else { "等待比赛谱面" }, download_rect, 0.43 * scale, if ready { GREEN } else { MUTED });
        }

        let self_status = match self.my_player() {
            Some(p) if p.submitted => {
                let score = p.score.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".to_owned());
                let acc = p.acc.map(|v| format!("{v:.2}%")).unwrap_or_else(|| "—".to_owned());
                (format!("{score} 分  ·  {acc}"), GREEN)
            }
            _ if room.is_some_and(|r| self.submitted_round == r.round && r.round >= 0) => ("成绩待服务器确认".to_owned(), AMBER),
            Some(p) if p.ready && ready => ("已确认就绪，请等待裁判".to_owned(), GREEN),
            _ if ready => ("等待服务器确认就绪".to_owned(), AMBER),
            _ if failed => ("请重试下载或联系裁判".to_owned(), RED),
            _ => ("等待准备完成".to_owned(), MUTED),
        };
        text_left(ui, "我的状态", x, row(0.835), 0.38 * scale, MUTED, w);
        text_left(ui, &self_status.0, x, row(0.92), 0.49 * scale, self_status.1, w);

        let players: &[PlayerView] = room.map_or(&[], |r| r.players.as_slice());
        let total = players.len();
        let online = players.iter().filter(|p| p.online).count();
        let ready_n = players.iter().filter(|p| p.ready).count();
        let submitted = players.iter().filter(|p| p.submitted).count();
        let rx = right.x + 0.033;
        let rw = right.w - 0.066;
        let ry = |fraction: f32| right.y + right.h * fraction;
        text_left(ui, &format!("选手名单  {total}"), rx, ry(0.09), 0.63 * scale, WHITE, rw);
        let stat_w = rw / 3.;
        for (i, (label, value, color)) in [("在线", online, ACCENT), ("就绪", ready_n, GREEN), ("交卷", submitted, AMBER)].iter().enumerate() {
            let r = Rect::new(rx + i as f32 * stat_w, ry(0.16), stat_w - 0.008, right.h * 0.137);
            rounded(ui, r, INNER);
            text_center(ui, &format!("{label} {value}/{total}"), r, 0.37 * scale, *color);
        }

        let name_w = rw * 0.42;
        let state_w = rw * 0.23;
        let score_x = rx + name_w + state_w;
        let score_w = rw - name_w - state_w;
        text_left(ui, "选手", rx + 0.01, ry(0.345), 0.37 * scale, MUTED, name_w - 0.02);
        text_left(ui, "状态", rx + name_w, ry(0.345), 0.37 * scale, MUTED, state_w);
        text_left(ui, "分数 / ACC", score_x, ry(0.345), 0.35 * scale, MUTED, score_w);

        let mut sorted: Vec<&PlayerView> = players.iter().collect();
        sorted.sort_by(|a, b| roster_order(a, b));
        let available = right.h * 0.445;
        let per_page = ((available / (0.095 * scale)).floor() as usize).clamp(1, 8);
        self.roster_pages = total.div_ceil(per_page).max(1);
        self.roster_page = self.roster_page.min(self.roster_pages - 1);
        let row_h = available / per_page as f32;
        if sorted.is_empty() {
            text_center(ui, "等待选手加入", block(right, 0.38, 0.82, 0.033), 0.5 * scale, MUTED);
        }
        for (i, p) in sorted.iter().skip(self.roster_page * per_page).take(per_page).enumerate() {
            let yy = ry(0.38) + i as f32 * row_h;
            let is_me = p.id == self.player_id;
            let r = Rect::new(rx, yy, rw, row_h - 0.005);
            rounded(ui, r, if is_me { BORDER } else { INNER });
            let name = if is_me { format!("{}（我）", p.name) } else { p.name.clone() };
            text_left(ui, &name, rx + 0.009, yy + r.h * 0.5, 0.43 * scale, if is_me { ACCENT } else { WHITE }, name_w - 0.019);
            let (label, color) = player_status(p);
            text_left(ui, label, rx + name_w, yy + r.h * 0.5, 0.36 * scale, color, state_w - 0.01);
            if p.submitted {
                let score = p.score.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".to_owned());
                let acc = p.acc.map(|v| format!("{v:.2}%")).unwrap_or_else(|| "—".to_owned());
                text_left(ui, &score, score_x, yy + r.h * 0.26, 0.42 * scale, WHITE, score_w - 0.006);
                text_left(ui, &acc, score_x, yy + r.h * 0.75, 0.33 * scale, MUTED, score_w - 0.006);
            } else {
                text_left(ui, "—", score_x, yy + r.h * 0.5, 0.41 * scale, MUTED, score_w);
            }
        }
        let pager_h = right.h * 0.10;
        let pager_y = ry(0.87);
        let nav_w = 0.22;
        self.btn_prev = Rect::new(rx, pager_y, nav_w, pager_h);
        self.btn_next = Rect::new(rx + rw - nav_w, pager_y, nav_w, pager_h);
        rounded(ui, self.btn_prev, if self.roster_page > 0 { BORDER } else { INNER });
        rounded(ui, self.btn_next, if self.roster_page + 1 < self.roster_pages { BORDER } else { INNER });
        text_center(ui, "上一页", self.btn_prev, 0.39 * scale, if self.roster_page > 0 { WHITE } else { MUTED });
        text_center(ui, "下一页", self.btn_next, 0.39 * scale, if self.roster_page + 1 < self.roster_pages { WHITE } else { MUTED });
        text_center(ui, &format!("{}/{}", self.roster_page + 1, self.roster_pages), Rect::new(rx + nav_w, pager_y, rw - 2. * nav_w, pager_h), 0.44 * scale, MUTED);
    }
}

#[cfg(test)]
mod competition_ui_tests {
    use super::*;

    #[test]
    fn submitted_players_sort_by_score_without_promoting_unsubmitted() {
        let mut players = [
            PlayerView { id: "waiting".into(), score: Some(999999.), ..Default::default() },
            PlayerView { id: "low".into(), submitted: true, score: Some(800000.), ..Default::default() },
            PlayerView { id: "high".into(), submitted: true, score: Some(970000.), ..Default::default() },
            PlayerView { id: "missing".into(), submitted: true, ..Default::default() },
            PlayerView { id: "waiting2".into(), ..Default::default() },
        ];
        players.sort_by(roster_order);
        assert_eq!(players.map(|p| p.id), ["high", "low", "missing", "waiting", "waiting2"].map(str::to_owned));
    }

    #[test]
    fn status_prioritizes_submission_and_connection() {
        let mut p = PlayerView { ready: true, ..Default::default() };
        assert_eq!(player_status(&p).0, "离线");
        p.online = true;
        assert_eq!(player_status(&p).0, "已就绪");
        p.submitted = true;
        p.online = false;
        assert_eq!(player_status(&p).0, "已提交");
    }
}
