//! 比赛模式：加入房间 → 自动下载谱面 → 手动准备 → 统一倒计时 → 自动开局 → 自动上报成绩 → 回到房间。
//!
//! 与比赛服务端（`SERVER`）通过 HTTP 通信，轮询房间状态；
//! 游玩时后台认证心跳继续运行，页面轮询暂停。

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
        Arc, Mutex,
    },
    time::Instant,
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
    pub online: Option<bool>,
    #[serde(default)]
    pub submitted: bool,
    #[serde(default)]
    pub acc: Option<f64>,
    #[serde(default)]
    pub score: Option<f64>,
}

// 沉彩杯 BP 由服务器统一裁决，客户端只发禁谱意向。
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct BpParticipant {
    id: String,
    name: String,
}
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct BpBan {
    player_id: String,
    slot: usize,
}
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct BpView {
    id: String,
    status: String,
    round_number: usize,
    #[serde(default)]
    candidates: Vec<RoomChart>,
    #[serde(default)]
    players: Vec<BpParticipant>,
    #[serde(default)]
    bans: Vec<BpBan>,
    #[serde(default)]
    picked_slot: Option<usize>,
}
impl BpView {
    fn banned(&self, slot: usize) -> Option<&BpBan> {
        self.bans.iter().find(|ban| ban.slot == slot)
    }
    fn can_ban(&self, id: &str) -> bool {
        self.status == "banning" && self.candidates.len() == 6
            && self.players.iter().any(|p| p.id == id)
            && !self.bans.iter().any(|ban| ban.player_id == id)
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RoomView {
    #[serde(default)]
    bp_mode: bool,
    #[serde(default)]
    bp: Option<BpView>,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub round: i64,
    /// 服务器可选的真实比赛轮次；round 仍仅用于协议和重置识别。
    #[serde(default)]
    pub round_number: Option<usize>,
    /// 新服务端显式公布心跳能力后才启用，兼容不支持心跳的旧服务器。
    #[serde(default)]
    pub heartbeat_interval_ms: Option<u64>,
    #[serde(default)]
    pub history_available: bool,
    #[serde(default)]
    pub score_round_guard: bool,
    #[serde(default)]
    pub round_history: Option<Vec<ServerRoundView>>,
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
pub struct ServerRoundView {
    #[serde(default)]
    pub round_number: usize,
    #[serde(default)]
    pub chart_name: String,
    #[serde(default)]
    pub status: String,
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

#[derive(Clone, Copy)]
struct ClockSample {
    sent: Instant,
    received: Instant,
}

struct RoomClock {
    server_ms_at_receive: f64,
    received: Instant,
    rtt_ms: f64,
}

impl RoomClock {
    fn from_sample(server_ms: f64, sample: ClockSample) -> Option<Self> {
        if !server_ms.is_finite() || server_ms <= 0. {
            return None;
        }
        let rtt_ms = sample.received.saturating_duration_since(sample.sent).as_secs_f64() * 1000.;
        Some(Self {
            server_ms_at_receive: server_ms + rtt_ms * 0.5,
            received: sample.received,
            rtt_ms,
        })
    }

    fn now_ms(&self) -> f64 {
        self.server_ms_at_receive + self.received.elapsed().as_secs_f64() * 1000.
    }
}

/// 本次入房后的观测记录。服务端协议当前没有完整历史接口，
/// 因此仅保留实际开局与观测到的成绩，不将重置/换谱当作比赛轮次。
#[derive(Default)]
struct RoundLog {
    records: Vec<RoundRecord>,
    current: Option<usize>,
}

struct RoundRecord {
    sequence: usize,
    server_round: i64,
    server_number: Option<usize>,
    chart_key: String,
    chart_name: String,
    start_at: f64,
    started: bool,
    ended: bool,
    finished: bool,
    players: Vec<PlayerView>,
    local_score: Option<PlayScore>,
}

impl RoundRecord {
    fn display_number(&self) -> usize {
        self.server_number.unwrap_or(self.sequence)
    }

    fn merge_players(&mut self, players: &[PlayerView]) {
        for p in players {
            if p.id.is_empty() {
                continue;
            }
            if let Some(old) = self.players.iter_mut().find(|x| x.id == p.id) {
                let old_result = (old.submitted, old.score, old.acc);
                *old = p.clone();
                if old_result.0 && !p.submitted {
                    old.submitted = true;
                    old.score = old_result.1;
                    old.acc = old_result.2;
                } else if old_result.0 && p.submitted {
                    old.score = p.score.or(old_result.1);
                    old.acc = p.acc.or(old_result.2);
                }
            } else {
                self.players.push(p.clone());
            }
        }
    }
}

impl RoundLog {
    fn current_record(&self) -> Option<&RoundRecord> {
        self.current.and_then(|i| self.records.get(i))
    }

    fn current_sequence(&self) -> Option<usize> {
        self.current_record().map(|r| r.sequence)
    }

    fn played_count(&self) -> usize {
        self.records.iter().filter(|r| r.started).count()
    }

    fn close_current(&mut self) {
        if let Some(i) = self.current.take() {
            if !self.records[i].started {
                // 裁判取消了还未开局的倒计时，不消耗显示轮次。
                debug_assert_eq!(i + 1, self.records.len());
                self.records.pop();
            } else {
                self.records[i].ended = true;
            }
        }
    }

    fn observe(&mut self, room: &RoomView) {
        if !matches!(room.status.as_str(), "countdown" | "playing" | "finished") {
            if room.status == "waiting" {
                self.close_current();
            }
            return;
        }
        let chart_key = room.chart.as_ref().map(RoomChart::key).unwrap_or_default();
        let same_round = self.current_record().is_some_and(|r| {
            r.server_round == room.round
                && r.chart_key == chart_key
                && (r.start_at <= 0. || room.start_at <= 0. || (r.start_at - room.start_at).abs() < 1.)
        });
        if !same_round {
            self.close_current();
            let sequence = self.records.len() + 1;
            self.current = Some(self.records.len());
            self.records.push(RoundRecord {
                sequence,
                server_round: room.round,
                server_number: room.round_number.filter(|n| *n > 0),
                chart_key,
                chart_name: room.chart.as_ref().map(|c| c.name.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "未知谱面".to_owned()),
                start_at: room.start_at,
                started: false,
                ended: false,
                finished: false,
                players: Vec::new(),
                local_score: None,
            });
        }
        if let Some(i) = self.current {
            let record = &mut self.records[i];
            if record.start_at <= 0. && room.start_at > 0. {
                record.start_at = room.start_at;
            }
            record.server_number = room.round_number.filter(|n| *n > 0).or(record.server_number);
            record.started |= matches!(room.status.as_str(), "playing" | "finished");
            record.finished |= room.status == "finished";
            record.ended |= record.finished;
            record.merge_players(&room.players);
        }
    }

    fn mark_started(&mut self, sequence: usize) {
        if let Some(record) = self.records.iter_mut().find(|r| r.sequence == sequence) {
            record.started = true;
        }
    }

    fn save_local(&mut self, sequence: usize, player_id: &str, nick: &str, score: PlayScore) {
        if let Some(record) = self.records.iter_mut().find(|r| r.sequence == sequence) {
            record.local_score = Some(score);
            if !record.players.iter().any(|p| p.id == player_id) {
                record.players.push(PlayerView { id: player_id.to_owned(), name: nick.to_owned(), ..Default::default() });
            }
        }
    }
}

#[derive(Clone, Copy)]
struct HeartbeatView {
    phase: &'static str,
    round: i64,
    received_bytes: u64,
    total_bytes: u64,
}

struct HeartbeatSignal {
    cancelled: AtomicBool,
    view: Mutex<HeartbeatView>,
    wake: tokio::sync::Notify,
}

impl HeartbeatSignal {
    fn update(&self, phase: &'static str, round: i64, received_bytes: u64, total_bytes: u64) {
        if let Ok(mut current) = self.view.lock() {
            let wake = current.phase != phase || current.round != round;
            *current = HeartbeatView { phase, round, received_bytes, total_bytes };
            if wake {
                self.wake.notify_one();
            }
        }
    }

    fn stop(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.wake.notify_one();
    }
}

enum NetMsg {
    Joined(JoinResp, ClockSample),
    State(RoomView, ClockSample),
    Downloaded(String, String),
    ReadyApplied { round: i64, key: String, ready: bool, downloaded: bool, error: Option<String> },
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

    /// 低往返延迟的服务端时钟采样，基于单调时钟推进。
    clock: Option<RoomClock>,
    heartbeat: Option<Arc<HeartbeatSignal>>,
    history: RoundLog,
    server_history: Option<Vec<RoundRecord>>,
    show_history: bool,
    history_index: usize,
    btn_history: Rect,
    btn_round_prev: Rect,
    btn_round_next: Rect,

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
    started_round: Option<usize>,
    /// 已上报成绩的轮次
    submitted_round: Option<usize>,
    /// 只有玩家点击「准备」才可设为 true；下载完毕只同步 downloaded。
    desired_ready: bool,
    /// 本轮至少有一次手动准备；开赛锁定时使用服务器最终确认的状态。
    manual_approved: bool,
    need_ready: bool,
    ready_inflight: bool,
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
    btn_ready: Rect,
    bp_selection: Option<usize>,
    bp_queued: Option<(String, usize)>,
    bp_inflight: bool,
    bp_details: bool,
    bp_cards: Vec<Rect>,
    btn_bp_confirm: Rect,
    btn_bp_toggle: Rect,
    hit_ready: bool,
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
            clock: None,
            heartbeat: None,
            history: RoundLog::default(),
            server_history: None,
            show_history: false,
            history_index: 0,
            btn_history: Rect::default(),
            btn_round_prev: Rect::default(),
            btn_round_next: Rect::default(),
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
            started_round: None,
            submitted_round: None,
            desired_ready: false,
            manual_approved: false,
            need_ready: false,
            ready_inflight: false,
            last_ready_ms: 0.,
            last_start_try_ms: 0.,
            msg: String::new(),
            msg_time: f32::NAN,
            btn_join: Rect::new(0., 0., 0., 0.),
            btn_code: Rect::new(0., 0., 0., 0.),
            btn_nick: Rect::new(0., 0., 0., 0.),
            btn_download: Rect::new(0., 0., 0., 0.),
            btn_ready: Rect::default(),
            bp_selection: None,
            bp_queued: None,
            bp_inflight: false,
            bp_details: false,
            bp_cards: Vec::new(),
            btn_bp_confirm: Rect::default(),
            btn_bp_toggle: Rect::default(),
            hit_ready: false,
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

    fn sync_clock(&mut self, server_time: f64, sample: ClockSample) {
        let Some(candidate) = RoomClock::from_sample(server_time, sample) else { return };
        // 用近期最小 RTT 的样本估算服务端现在的时间，避免把较慢响应当作时钟偏移。
        if self.clock.as_ref().is_none_or(|old| candidate.rtt_ms < old.rtt_ms || old.received.elapsed().as_secs() >= 15) {
            self.clock = Some(candidate);
        }
    }

    fn remaining_ms(&self) -> f64 {
        match (&self.room, &self.clock) {
            (Some(room), Some(clock)) if room.start_at.is_finite() && room.start_at > 0. => {
                room.start_at - clock.now_ms()
            }
            _ => f64::INFINITY,
        }
    }

    fn history_count(&self) -> usize {
        self.server_history.as_ref().map(Vec::len).unwrap_or_else(|| self.history.played_count())
    }

    fn round_label(&self) -> String {
        if let Some(record) = self.history.current_record() {
            if let Some(n) = record.server_number {
                return format!("第 {n} 轮");
            }
            return format!("本次第 {} 轮", record.sequence);
        }
        if let Some(n) = self.room.as_ref().and_then(|r| r.round_number).filter(|n| *n > 0) {
            return format!("待开第 {n} 轮");
        }
        format!("本次待开第 {} 轮", self.history.played_count() + 1)
    }

    fn configure_heartbeat(&mut self, room: &RoomView) {
        let Some(interval) = room.heartbeat_interval_ms.filter(|i| (1000..=60_000).contains(i)) else {
            if let Some(signal) = self.heartbeat.take() {
                signal.stop();
            }
            return;
        };
        if self.heartbeat.is_some() || self.player_id.is_empty() || self.token.is_empty() {
            return;
        }
        let signal = Arc::new(HeartbeatSignal {
            cancelled: AtomicBool::new(false),
            view: Mutex::new(HeartbeatView { phase: "waiting", round: room.round, received_bytes: 0, total_bytes: 0 }),
            wake: tokio::sync::Notify::new(),
        });
        self.heartbeat = Some(Arc::clone(&signal));
        let (code, player_id, token) = (self.code.clone(), self.player_id.clone(), self.token.clone());
        Task::new(async move {
            // 低频后台请求在游玩时仍可运行，不阻塞游戏主线程。
            let delay = std::time::Duration::from_millis(interval.clamp(2000, 15_000));
            while !signal.cancelled.load(Ordering::Relaxed) {
                let view = match signal.view.lock() {
                    Ok(view) => *view,
                    Err(_) => break,
                };
                let _ = CLIENT
                    .post(format!("{SERVER}/api/rooms/{code}/heartbeat"))
                    .timeout(std::time::Duration::from_secs(5))
                    .json(&serde_json::json!({
                        "playerId": player_id,
                        "token": token,
                        "phase": view.phase,
                        "round": view.round,
                        "receivedBytes": view.received_bytes,
                        "totalBytes": view.total_bytes,
                    }))
                    .send()
                    .await;
                if signal.cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let _ = tokio::time::timeout(delay, signal.wake.notified()).await;
            }
        });
    }

    fn update_heartbeat_phase(&self) {
        let Some(signal) = &self.heartbeat else { return };
        let Some(room) = &self.room else { return };
        let (phase, received, total) = if let Some(progress) = &self.progress {
            (if progress.importing.load(Ordering::Relaxed) { "importing" } else { "downloading" },
                progress.received.load(Ordering::Relaxed), progress.total.load(Ordering::Relaxed))
        } else if self.my_player().is_some_and(|p| p.submitted) {
            ("submitted", 0, 0)
        } else if self.submitted_round.is_some() && self.submitted_round == self.history.current_sequence() {
            ("awaiting_confirmation", 0, 0)
        } else if self.started_round.is_some() && self.started_round == self.history.current_sequence() {
            ("returned", 0, 0)
        } else if !self.failed_key.is_empty() && self.failed_key == self.chart_key() {
            ("download_failed", 0, 0)
        } else if self.my_player().is_some_and(|p| p.ready) && self.desired_ready && self.local_downloaded() {
            ("ready", 0, 0)
        } else {
            ("waiting", 0, 0)
        };
        signal.update(phase, room.round, received, total);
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

    fn local_downloaded(&self) -> bool {
        let key = self.chart_key();
        self.ready_path.is_some() && !key.is_empty() && self.ready_key == key
    }

    fn toggle_ready(&mut self) {
        if !self.room.as_ref().is_some_and(|r| r.status == "waiting") || !self.local_downloaded()
            || self.ready_inflight || self.need_ready {
            return;
        }
        self.desired_ready = !self.desired_ready;
        if self.desired_ready {
            self.manual_approved = true;
        }
        self.need_ready = true;
        self.set_msg(if self.desired_ready { "正在确认准备…" } else { "正在取消准备…" });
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
            let sent = Instant::now();
            let resp = CLIENT
                .post(&url)
                .json(&serde_json::json!({ "name": nick, "bpCapable": true }))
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
            Ok(NetMsg::Joined(resp, ClockSample { sent, received: Instant::now() }))
        }));
        self.set_msg("正在加入…");
    }

    fn start_poll(&mut self) {
        if self.player_id.is_empty() {
            return;
        }
        let url = format!("{}/api/rooms/{}/state", SERVER, self.code);
        let include_history = self.show_history && self.room.as_ref().is_some_and(|r| r.history_available);
        self.task = Some(Task::new(async move {
            let sent = Instant::now();
            let mut request = CLIENT.get(&url);
            if include_history {
                request = request.query(&[("includeHistory", "1")]);
            }
            let resp = request.send()
                .await
                .map_err(|e| anyhow!("网络错误: {e}"))?
                .error_for_status()?;
            let room: RoomView = resp.json().await.map_err(|e| anyhow!("解析失败: {e}"))?;
            Ok(NetMsg::State(room, ClockSample { sent, received: Instant::now() }))
        }));
    }

    fn bp_visible(&self) -> bool {
        self.room.as_ref().is_some_and(|r| r.status == "waiting" && r.bp.as_ref()
            .is_some_and(|bp| matches!(bp.status.as_str(), "banning" | "awaiting_draw")
                || (bp.status == "drawn" && self.bp_details)))
    }

    fn bp_can_ban(&self) -> bool {
        !self.poll_failed && self.last_state_rt.is_some_and(|rt| self.last_rt - rt < 5.)
            && !self.bp_inflight && self.bp_queued.is_none()
            && self.room.as_ref().is_some_and(|r| r.status == "waiting" &&
                r.bp.as_ref().is_some_and(|bp| bp.can_ban(&self.player_id)))
    }

    fn send_queued_ban(&mut self) {
        if self.task.is_some() { return; }
        let Some((bp_id, slot)) = self.bp_queued.take() else { return; };
        let valid = self.room.as_ref().is_some_and(|r| r.status == "waiting" &&
            r.bp.as_ref().is_some_and(|bp| bp.id == bp_id && bp.can_ban(&self.player_id) && bp.banned(slot).is_none()));
        if !valid {
            self.set_msg("BP 状态已变化，请重新选择");
            return;
        }
        let (code, player_id, token) = (self.code.clone(), self.player_id.clone(), self.token.clone());
        self.bp_inflight = true;
        self.task = Some(Task::new(async move {
            let sent = Instant::now();
            let resp = CLIENT.post(format!("{SERVER}/api/rooms/{code}/bp/ban"))
                .timeout(std::time::Duration::from_secs(8))
                .json(&serde_json::json!({"playerId": player_id, "token": token, "bpId": bp_id, "slot": slot}))
                .send().await?;
            let status = resp.status();
            let value: serde_json::Value = resp.json().await?;
            if !status.is_success() {
                return Ok(NetMsg::Failed(value.get("error").and_then(|e| e.as_str())
                    .unwrap_or("禁谱未确认，正在同步").to_owned()));
            }
            let room = serde_json::from_value::<RoomView>(value.get("room").cloned().ok_or_else(|| anyhow!("服务器未返回 BP 状态"))?)?;
            Ok(NetMsg::State(room, ClockSample {sent, received: Instant::now()}))
        }));
    }

    /// 与房间轮询共用一个任务槽，避免旧轮询响应覆盖最新准备操作。
    fn push_ready(&mut self) {
        if self.task.is_some() || self.player_id.is_empty() || !self.need_ready {
            return;
        }
        let Some(room) = &self.room else { return };
        if room.status != "waiting" {
            self.need_ready = false;
            return;
        }
        let round = room.round;
        let key = self.chart_key();
        let downloaded = self.local_downloaded();
        let ready = self.desired_ready && self.manual_approved && downloaded;
        let guard = room.score_round_guard;
        let (code, player_id, token) = (self.code.clone(), self.player_id.clone(), self.token.clone());
        self.need_ready = false;
        self.ready_inflight = true;
        self.last_ready_ms = Self::local_now_ms();
        self.task = Some(Task::new(async move {
            let mut payload = serde_json::json!({
                "playerId": player_id,
                "token": token,
                "ready": ready,
                "downloaded": downloaded,
            });
            if guard {
                payload["round"] = serde_json::json!(round);
            }
            let error = match CLIENT
                .post(format!("{SERVER}/api/rooms/{code}/ready"))
                .timeout(std::time::Duration::from_secs(6))
                .json(&payload)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => None,
                Ok(resp) => Some(format!("准备状态未确认 ({})，正在重新同步", resp.status())),
                Err(_) => Some("准备状态发送失败，正在重新同步".to_owned()),
            };
            Ok(NetMsg::ReadyApplied { round, key, ready, downloaded, error })
        }));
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
            // 下载完成仅同步 downloaded；玩家仍须手动点击准备。
            Ok(NetMsg::Downloaded(key, local_path))
        }));
        self.set_msg("正在下载谱面…");
    }

    /// 上报成绩（每轮一次）
    fn submit_score(&mut self, score: PlayScore) {
        let Some(sequence) = self.started_round else { return };
        self.history.save_local(sequence, &self.player_id, &self.nick, score.clone());
        if self.submitted_round == Some(sequence) || self.player_id.is_empty() {
            return;
        }
        // 旧轮成绩不能误提交到已被裁判重置的新轮。
        if self.history.current_sequence() != Some(sequence) {
            self.set_msg("轮次已切换：成绩保留在本地历史，未提交到新轮");
            return;
        }
        self.submitted_round = Some(sequence);
        let (code, player_id, token) = (self.code.clone(), self.player_id.clone(), self.token.clone());
        let guard = self.room.as_ref().filter(|r| r.score_round_guard).map(|r| (r.round, r.start_at));
        self.set_msg("正在上报成绩…");
        Task::new(async move {
            let mut payload = serde_json::json!({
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
            });
            if let Some((round, start_at)) = guard {
                payload["round"] = serde_json::json!(round);
                payload["startAt"] = serde_json::json!(start_at);
            }
            let _ = CLIENT
                .post(format!("{SERVER}/api/rooms/{code}/score"))
                .json(&payload)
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
        self.bp_selection = None;
        self.bp_queued = None;
        self.bp_inflight = false;
        self.bp_details = false;
        self.bp_cards.clear();
        self.stage = Stage::Join;
        self.ready_path = None;
        self.ready_key.clear();
        self.downloading_key.clear();
        self.failed_key.clear();
        self.progress = None;
        self.started_round = None;
        self.submitted_round = None;
        self.clock = None;
        if let Some(signal) = self.heartbeat.take() {
            signal.stop();
        }
        self.history = RoundLog::default();
        self.server_history = None;
        self.show_history = false;
        self.history_index = 0;
        self.last_state_rt = None;
        self.poll_failed = false;
        self.roster_page = 0;
        self.roster_pages = 1;
        self.desired_ready = false;
        self.manual_approved = false;
        self.need_ready = false;
        self.ready_inflight = false;
        self.last_ready_ms = 0.;
        self.last_start_try_ms = 0.;
        self.poll_timer = 0.;
    }

    fn handle_state(&mut self, mut room: RoomView, sample: ClockSample) {
        self.sync_clock(room.server_time, sample);
        self.history.observe(&room);
        if let Some(records) = room.round_history.take() {
            let first = self.server_history.is_none();
            let mut history: Vec<_> = records.into_iter().filter(|r| r.round_number > 0).map(|mut r| {
                let local_score = self.history.records.iter()
                    .find(|local| local.server_number == Some(r.round_number))
                    .and_then(|local| local.local_score.clone());
                if local_score.is_some() && !r.players.iter().any(|p| p.id == self.player_id) {
                    r.players.push(PlayerView { id: self.player_id.clone(), name: self.nick.clone(), ..Default::default() });
                }
                RoundRecord {
                    sequence: r.round_number,
                    server_round: -1,
                    server_number: Some(r.round_number),
                    chart_key: String::new(),
                    chart_name: r.chart_name,
                    start_at: 0.,
                    started: true,
                    ended: r.status != "playing",
                    finished: r.status == "finished",
                    players: r.players,
                    local_score,
                }
            }).collect();
            history.sort_by_key(|r| r.sequence);
            history.dedup_by_key(|r| r.sequence);
            if first && self.show_history {
                self.history_index = history.len().saturating_sub(1);
                self.roster_page = 0;
            }
            self.server_history = Some(history);
        }
        self.configure_heartbeat(&room);
        self.last_state_rt = Some(self.last_rt);
        self.poll_failed = false;
        let previous_bp = self.room.as_ref().and_then(|r| r.bp.as_ref()).map(|bp| bp.id.as_str());
        let current_bp = room.bp.as_ref().map(|bp| bp.id.as_str());
        if previous_bp != current_bp {
            self.bp_selection = None;
            self.bp_queued = None;
            self.bp_details = false;
            self.show_history = false;
        }
        if let Some(bp) = &room.bp {
            if !bp.can_ban(&self.player_id) || self.bp_selection.is_some_and(|slot| bp.banned(slot).is_some()) {
                self.bp_selection = None;
            }
            if bp.status == "drawn" && self.room.as_ref().and_then(|r| r.bp.as_ref()).is_some_and(|old| old.status != "drawn") {
                self.set_msg("BP 抽取完成，正在准备所选谱面");
                self.bp_details = false;
            }
        }
        if room.status != "waiting" { self.bp_details = false; }

        let new_key = room.chart.as_ref().map(|it| it.key()).unwrap_or_default();

        // 1. 换谱或新一轮等待时必须重新手动准备。
        let old_key = self.chart_key();
        let reset = room.status == "waiting" && room.round != self.last_round;
        if old_key != new_key || reset {
            self.desired_ready = false;
            self.manual_approved = false;
            self.need_ready = false;
        }

        // 裁判换谱：本地旧谱作废，回到「待下载」
        {
            if new_key.is_empty() {
                self.failed_key.clear();
            }
            if self.ready_path.is_some() && self.ready_key != new_key {
                self.ready_path = None;
                self.ready_key.clear();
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
            self.last_round = room.round;
        } else if room.round != self.last_round && room.status != "waiting" {
            self.last_round = room.round;
        }

        // 只有等待阶段允许准备、取消；服务器状态用于确认请求结果。
        // 正式倒计时后以服务端锁定的准备状态为准，避免取消与裁判开赛竞态。
        let me = room.players.iter().find(|it| it.id == self.player_id);
        if room.status == "waiting" {
            if let Some(me) = me {
                let downloaded = self.ready_path.is_some() && self.ready_key == new_key && !new_key.is_empty();
                let desired = self.desired_ready && self.manual_approved && downloaded;
                let now = Self::local_now_ms();
                if !self.ready_inflight && (me.ready != desired || me.downloaded != downloaded)
                    && now - self.last_ready_ms > 1500. {
                    self.need_ready = true;
                }
            }
        } else {
            self.need_ready = false;
            if matches!(room.status.as_str(), "countdown" | "playing") {
                self.desired_ready = self.manual_approved && me.is_some_and(|p| p.ready);
            }
        }

        room.code = if room.code.is_empty() { self.code.clone() } else { room.code };
        self.room = Some(room);
    }

    /// 统一处理网络任务结果
    fn handle_net(&mut self, result: Result<NetMsg>, download: bool) {
        match result {
            Ok(NetMsg::Joined(resp, sample)) => {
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
                        self.handle_state(room, sample);
                    }
                }
            }
            Ok(NetMsg::State(room, sample)) => {
                self.handle_state(room, sample);
            }
            Ok(NetMsg::Downloaded(key, path)) => {
                self.progress = None;
                self.downloading_key.clear();
                if !key.is_empty() && key == self.chart_key() {
                    self.ready_key = key;
                    self.ready_path = Some(path);
                    self.desired_ready = false;
                    self.manual_approved = false;
                    self.need_ready = self.room.as_ref().is_some_and(|r| r.status == "waiting");
                    self.set_msg("谱面已下载，请手动点击准备");
                }
            }
            Ok(NetMsg::ReadyApplied { round, key, ready, downloaded, error }) => {
                self.ready_inflight = false;
                let same = self.room.as_ref().is_some_and(|r| r.round == round && r.status == "waiting")
                    && self.chart_key() == key;
                if same {
                    if let Some(error) = error {
                        self.set_msg(error);
                    } else {
                        let player_id = &self.player_id;
                        if let Some(player) = self.room.as_mut().and_then(|r| r.players.iter_mut().find(|p| p.id == *player_id)) {
                            player.ready = ready;
                            player.downloaded = downloaded;
                        }
                        self.set_msg(if ready { "已准备，等待裁判" } else if downloaded { "未准备，可点击准备" } else { "等待下载谱面" });
                    }
                }
                // 立即获取真实服务器快照，下一步必须以确认后的状态为准。
                self.poll_timer = 10.;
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

impl Drop for CompetitionPage {
    fn drop(&mut self) {
        if let Some(signal) = self.heartbeat.take() {
            signal.stop();
        }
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
            if self.bp_inflight {
                self.bp_inflight = false;
                self.poll_timer = 10.;
            }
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

        // 禁谱请求优先于下一次轮询，避免点击时恰好遇到轮询而丢失。
        self.send_queued_ban();

        // 自动同步下载状态，但只有手动点击后才会发送 ready=true。
        if self.need_ready && self.task.is_none() {
            self.push_ready();
        }

        // 等待/倒计时阶段加快轮询，减少收到倒计时的延迟。其余阶段降低请求频率。
        // 游玩时本页不 update；独立后台任务负责心跳。
        let interval = if self.poll_failed { 1.0 } else if self.room.as_ref().is_some_and(|r| matches!(r.status.as_str(), "waiting" | "countdown")) { 0.25 } else { 0.65 };
        if self.task.is_none() {
            self.poll_timer += dt;
            if self.poll_timer >= interval {
                self.poll_timer = 0.;
                self.start_poll();
            }
        }

        // 成绩上报
        let pending = PENDING_SCORE.with(|it| it.borrow_mut().take());
        if let Some(score) = pending {
            self.submit_score(score);
        }

        self.update_heartbeat_phase();

        // 倒计时结束 / 服务器已开局 → 自动进入游玩（无需玩家再点一次）
        if let Some(room) = &self.room {
            let sequence = self.history.current_sequence();
            let should_start = match room.status.as_str() {
                "playing" => true,
                "countdown" => self.remaining_ms() <= 0.,
                _ => false,
            };
            if should_start && sequence.is_some() && self.started_round != sequence
                && self.local_downloaded() && self.manual_approved && self.desired_ready
                && self.my_player().is_some_and(|p| p.ready && p.downloaded) {
                let now = Self::local_now_ms();
                if now - self.last_start_try_ms > 1000. {
                    self.last_start_try_ms = now;
                    if self.try_start_play(s) {
                        self.started_round = sequence;
                        if let Some(sequence) = sequence {
                            self.history.mark_started(sequence);
                        }
                        if let (Some(signal), Some(room)) = (&self.heartbeat, &self.room) {
                            signal.update("playing", room.round, 0, 0);
                        }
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
        if self.stage == Stage::Lobby && self.bp_visible() {
            if hit_rect(self.btn_bp_toggle, p) {
                self.bp_details = false;
                return Ok(true);
            }
            if self.bp_can_ban() {
                if hit_rect(self.btn_bp_confirm, p) {
                    if let (Some(slot), Some(bp)) = (self.bp_selection, self.room.as_ref().and_then(|r| r.bp.as_ref())) {
                        if bp.banned(slot).is_none() {
                            self.bp_queued = Some((bp.id.clone(), slot));
                            self.set_msg("正在提交禁谱…");
                        }
                    }
                    return Ok(true);
                }
                if let Some(slot) = self.bp_cards.iter().position(|r| hit_rect(*r, p)) {
                    if self.room.as_ref().and_then(|r| r.bp.as_ref()).is_some_and(|bp| bp.banned(slot).is_none()) {
                        self.bp_selection = Some(slot);
                    }
                    return Ok(true);
                }
            }
            return Ok(true);
        }
        if self.stage == Stage::Lobby && hit_rect(self.btn_bp_toggle, p) {
            self.bp_details = true;
            return Ok(true);
        }
        if self.stage == Stage::Lobby && hit_rect(self.btn_history, p) {
            self.show_history = !self.show_history;
            self.history_index = self.history_count().saturating_sub(1);
            self.roster_page = 0;
            return Ok(true);
        }
        if self.stage == Stage::Lobby && self.show_history {
            if self.history_index > 0 && hit_rect(self.btn_round_prev, p) {
                self.history_index -= 1;
                self.roster_page = 0;
                return Ok(true);
            }
            if self.history_index + 1 < self.history_count() && hit_rect(self.btn_round_next, p) {
                self.history_index += 1;
                self.roster_page = 0;
                return Ok(true);
            }
        }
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
        if self.hit_ready && hit_rect(self.btn_ready, p) {
            self.toggle_ready();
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
        self.hit_ready = false;
        self.btn_bp_toggle = Rect::default();
        self.btn_bp_confirm = Rect::default();
        self.bp_cards.clear();
        if self.stage == Stage::Join {
            self.render_join(ui, body, scale);
        } else if self.bp_visible() {
            self.render_bp(ui, body, scale);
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

fn presence_reliable(players: &[PlayerView], my_id: &str, fresh: bool) -> bool {
    // 服务端未提供 online 或未实现 HTTP 玩家心跳时，不将未知状态当作离线。
    let reported_online = players.iter().any(|p| p.online == Some(true));
    let contradictory = fresh && players.iter().any(|p| p.id == my_id && p.online == Some(false));
    reported_online && !contradictory
}

fn player_status(p: &PlayerView, reliable: bool) -> (&'static str, Color) {
    if p.submitted {
        ("已提交", GREEN)
    } else if reliable && p.online == Some(false) {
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

        text_left(ui, "沉彩杯定制版", lx, left.y + left.h * 0.10, 0.83 * scale, WHITE, lw);
        text_left(ui, "六选二禁一抽 · 同步比赛", lx, left.y + left.h * 0.19, 0.44 * scale, MUTED, lw);
        let steps = [
            ("01", "加入房间", "向裁判获取六位房间码"),
            ("02", "BP 与准备", "每人禁一首，抽谱后准备"),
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

    fn render_bp(&mut self, ui: &mut Ui, body: Rect, scale: f32) {
        let Some(bp) = self.room.as_ref().and_then(|r| r.bp.as_ref()).cloned() else { return; };
        let can_ban = self.bp_can_ban();
        let drawn = bp.status == "drawn";
        let own_ban = bp.bans.iter().find(|ban| ban.player_id == self.player_id);
        let x = body.x + 0.045;
        let w = body.w - 0.09;
        let y = |t: f32| body.y + body.h * t;
        let violet = Color::new(0.73, 0.60, 1.0, 1.);
        rounded(ui, body, PANEL);
        ui.fill_rect(Rect::new(x, y(0.03), 0.05, body.h * 0.10), violet);
        text_left(ui, &format!("沉彩杯 BP · 第 {} 轮", bp.round_number), x + 0.072, y(0.07), 0.76 * scale, WHITE, w - 0.36);
        let count = format!("已禁 {}/2", bp.bans.len());
        let counter = Rect::new(x+w-0.29,y(0.024),0.29,body.h*0.10);
        if drawn {
            self.btn_bp_toggle = counter;
            rounded(ui, counter, BORDER);
            text_center(ui, "返回房间", counter, 0.43 * scale, ACCENT);
        } else {
            rounded(ui, counter, INNER);
            text_center(ui, &count, counter, 0.48 * scale, violet);
        }
        let half = (w-0.018)/2.;
        for (i, player) in bp.players.iter().take(2).enumerate() {
            let r = Rect::new(x+i as f32*(half+0.018),y(0.145),half,body.h*0.102);
            let label = if bp.bans.iter().any(|b| b.player_id==player.id) {"已禁谱"} else {"待禁谱"};
            let me = player.id == self.player_id;
            rounded(ui,r,INNER);
            text_left(ui,&format!("{}{}",player.name,if me {"（我）"} else {""}),r.x+0.023,r.y+r.h*0.5,0.45*scale,WHITE,r.w-0.25);
            text_center(ui,label,Rect::new(r.x+r.w-0.23,r.y,0.21,r.h),0.40*scale,if label=="已禁谱" {GREEN} else {AMBER});
        }
        let gap = 0.018;
        let cw = (w-gap*2.)/3.;
        let ch = body.h*0.245;
        for (slot, chart) in bp.candidates.iter().take(6).enumerate() {
            let rect=Rect::new(x+(slot%3) as f32*(cw+gap),y(0.275)+(slot/3) as f32*(ch+body.h*0.025),cw,ch);
            self.bp_cards.push(rect);
            let banned=bp.banned(slot);
            let picked=bp.picked_slot==Some(slot);
            let selected=can_ban && self.bp_selection==Some(slot);
            let border=if picked {GREEN} else if selected {violet} else if banned.is_some() {RED} else {BORDER};
            rounded(ui,rect,border);
            let inset=Rect::new(rect.x+0.003,rect.y+0.003,rect.w-0.006,rect.h-0.006);
            rounded(ui,inset,if selected {Color::new(0.19,0.15,0.30,1.)} else {INNER});
            let name=if chart.name.is_empty() {"未命名谱面"} else {chart.name.as_str()};
            let label=if picked {"抽中".to_owned()} else if let Some(ban)=banned {
                format!("{} 禁用",bp.players.iter().find(|p|p.id==ban.player_id).map_or("选手",|p|p.name.as_str()))
            } else if selected {"已选 · 待确认".to_owned()} else if drawn {"未抽中".to_owned()} else {"可禁".to_owned()};
            text_left(ui,&label,rect.x+0.025,rect.y+rect.h*0.22,0.38*scale,if picked {GREEN} else if banned.is_some() {RED} else if selected {violet} else {MUTED},rect.w-0.05);
            text_left(ui,name,rect.x+0.025,rect.y+rect.h*0.52,0.57*scale,if banned.is_some() {MUTED} else {WHITE},rect.w-0.05);
            let detail=chart.level.as_deref().filter(|s|!s.is_empty()).unwrap_or("比赛谱面");
            text_left(ui,detail,rect.x+0.025,rect.y+rect.h*0.81,0.39*scale,MUTED,rect.w-0.05);
        }
        let busy=self.bp_inflight||self.bp_queued.is_some();
        let footer=if drawn {"已随机抽中一张谱面，返回房间准备。"}
            else if busy {"正在提交，请等待服务器确认。"}
            else if bp.status=="awaiting_draw" {"两位选手已禁谱，等待裁判从剩余四首中随机抽取。"}
            else if own_ban.is_some() {"你已禁谱，等待另一位选手。"}
            else if can_ban {"点击一张想禁用的谱面，再确认禁谱。"}
            else if self.poll_failed {"正在重连，请等待同步。"} else {"等待 BP 状态同步。"};
        text_left(ui,footer,x,y(0.89),0.42*scale,MUTED,if can_ban||busy {w-0.54} else {w});
        if can_ban||busy {
            self.btn_bp_confirm=Rect::new(x+w-0.48,y(0.83),0.48,body.h*0.125);
            let enabled=can_ban&&self.bp_selection.is_some();
            rounded(ui,self.btn_bp_confirm,if enabled {violet} else {BORDER});
            text_center(ui,if busy {"提交中…"} else {"确认禁谱"},self.btn_bp_confirm,0.54*scale,if enabled {BG} else {MUTED});
        }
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
        let bp_mode = room.is_some_and(|r| r.bp_mode);
        let drawn = room.and_then(|r| r.bp.as_ref()).is_some_and(|bp| bp.status == "drawn");
        let (phase, phase_color) = match status {
            "waiting" if bp_mode && !drawn => ("等待裁判开启 BP", ACCENT),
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
            if !countdown.is_finite() { "正在同步时间".to_owned() }
            else if countdown > 10_000. { "准备倒计时".to_owned() }
            else if countdown > 0. { format!("{:.0} 秒", (countdown / 1000.).ceil()) }
            else { "正在进入比赛".to_owned() }
        } else if room.is_some() {
            self.round_label()
        } else { "正在同步".to_owned() };
        let heading = if status == "countdown" { format!("{} · 即将开始", self.round_label()) } else { phase.to_owned() };
        text_left(ui, &heading, stage_box.x + 0.025, row(0.215), 0.44 * scale, phase_color, stage_box.w - 0.05);
        text_left(ui, &second_line, stage_box.x + 0.025, row(0.32),
            if status == "countdown" { 0.98 * scale } else { 0.72 * scale }, WHITE, stage_box.w - 0.05);

        if bp_mode && drawn && status == "waiting" {
            self.btn_bp_toggle = Rect::new(stage_box.x + stage_box.w - 0.26, row(0.17), 0.235, left.h * 0.087);
            rounded(ui, self.btn_bp_toggle, BORDER);
            text_center(ui, "BP 结果", self.btn_bp_toggle, 0.40 * scale, ACCENT);
        }
        text_left(ui, if bp_mode && drawn { "BP 抽中谱面" } else { "本轮谱面" }, x, row(0.455), 0.42 * scale, MUTED, w);
        let chart = room.and_then(|r| r.chart.as_ref());
        text_left(ui, chart.map_or(if bp_mode { "等待六谱候选池" } else { "裁判尚未选谱" }, |c| if c.name.is_empty() { "未命名谱面" } else { c.name.as_str() }),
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
        } else if ready && status == "waiting" {
            self.btn_ready = download_rect;
            let busy = self.ready_inflight || self.need_ready;
            self.hit_ready = !busy;
            rounded(ui, download_rect, if busy { BORDER } else if self.desired_ready { INNER } else { ACCENT });
            text_center(ui, if busy { "正在同步准备状态…" } else if self.desired_ready { "取消准备" } else { "准备" },
                download_rect, 0.54 * scale, if busy { MUTED } else if self.desired_ready { AMBER } else { BG });
        } else {
            rounded(ui, download_rect, INNER);
            text_center(ui, if ready { "准备状态已锁定" } else { "等待比赛谱面" }, download_rect, 0.43 * scale, if ready { GREEN } else { MUTED });
        }

        let self_status = match self.my_player() {
            Some(p) if p.submitted => {
                let score = p.score.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".to_owned());
                let acc = p.acc.map(|v| format!("{v:.2}%")).unwrap_or_else(|| "—".to_owned());
                (format!("{score} 分  ·  {acc}"), GREEN)
            }
            _ if self.submitted_round.is_some() && self.submitted_round == self.history.current_sequence() => ("成绩待服务器确认".to_owned(), AMBER),
            Some(p) if p.ready && ready && self.desired_ready => ("已准备，请等待裁判".to_owned(), GREEN),
            _ if ready && status != "waiting" => ("未准备，本轮不自动开局".to_owned(), AMBER),
            _ if ready && self.desired_ready => ("等待服务器确认准备".to_owned(), AMBER),
            _ if ready => ("谱面已下载 · 尚未准备".to_owned(), AMBER),
            _ if failed => ("请重试下载或联系裁判".to_owned(), RED),
            _ => ("等待准备完成".to_owned(), MUTED),
        };
        text_left(ui, "我的状态", x, row(0.835), 0.38 * scale, MUTED, w);
        text_left(ui, &self_status.0, x, row(0.92), 0.49 * scale, self_status.1, w);

        let live_players: &[PlayerView] = room.map_or(&[], |r| r.players.as_slice());
        let history_count = self.history_count();
        self.history_index = self.history_index.min(history_count.saturating_sub(1));
        let history_record = if self.show_history {
            if let Some(history) = &self.server_history {
                history.get(self.history_index)
            } else {
                self.history.records.iter().filter(|r| r.started).nth(self.history_index)
            }
        } else {
            None
        };
        let players: &[PlayerView] = if self.show_history {
            history_record.map_or(&[], |r| r.players.as_slice())
        } else {
            live_players
        };
        let total = players.len();
        let reliable = fresh && presence_reliable(live_players, &self.player_id, fresh);
        let online = live_players.iter().filter(|p| p.online == Some(true)).count();
        let online_known = live_players.iter().filter(|p| p.online.is_some()).count();
        let ready_n = players.iter().filter(|p| p.ready).count();
        let submitted = players.iter().filter(|p| p.submitted).count();
        let rx = right.x + 0.033;
        let rw = right.w - 0.066;
        let ry = |fraction: f32| right.y + right.h * fraction;

        self.btn_history = Rect::new(rx + rw - 0.235, ry(0.035), 0.235, right.h * 0.108);
        rounded(ui, self.btn_history, if self.show_history { ACCENT } else { BORDER });
        text_center(ui, if self.show_history { "返回本轮" } else { "历史成绩" }, self.btn_history, 0.38 * scale, if self.show_history { BG } else { WHITE });
        text_left(ui, &if self.show_history { (if self.server_history.is_some() { "服务器历史" } else { "本次历史（本地）" }).to_owned() } else { format!("选手名单  {total}") }, rx, ry(0.09), 0.51 * scale, WHITE, rw - 0.25);

        if self.show_history {
            let nav_h = right.h * 0.137;
            let nav_w = 0.15;
            self.btn_round_prev = Rect::new(rx, ry(0.16), nav_w, nav_h);
            self.btn_round_next = Rect::new(rx + rw - nav_w, ry(0.16), nav_w, nav_h);
            rounded(ui, self.btn_round_prev, if self.history_index > 0 { BORDER } else { INNER });
            rounded(ui, self.btn_round_next, if self.history_index + 1 < history_count { BORDER } else { INNER });
            text_center(ui, "上轮", self.btn_round_prev, 0.38 * scale, if self.history_index > 0 { WHITE } else { MUTED });
            text_center(ui, "下轮", self.btn_round_next, 0.38 * scale, if self.history_index + 1 < history_count { WHITE } else { MUTED });
            let mid = Rect::new(rx + nav_w + 0.008, ry(0.16), rw - 2. * nav_w - 0.016, nav_h);
            rounded(ui, mid, INNER);
            if let Some(record) = history_record {
                let round_state = if record.finished { "已结束" } else if record.ended { "记录可能不全" } else { "进行中" };
                text_center(ui, &format!("第 {} 轮  ·  {}", record.display_number(), round_state), block(mid, 0.0, 0.5, 0.005), 0.37 * scale, ACCENT);
                text_center(ui, &record.chart_name, block(mid, 0.5, 1., 0.005), 0.37 * scale, WHITE);
            } else {
                text_center(ui, "暂无开局记录", mid, 0.39 * scale, MUTED);
            }
        } else {
            let online_text = if reliable && online_known == total {
                format!("在线 {online}/{total}")
            } else if reliable {
                format!("在线 {online}+")
            } else {
                "在线 未确认".to_owned()
            };
            let stats = [
                (online_text, if reliable { ACCENT } else { MUTED }),
                (format!("就绪 {ready_n}/{total}"), GREEN),
                (format!("交卷 {submitted}/{total}"), AMBER),
            ];
            let stat_w = rw / 3.;
            for (i, (label, color)) in stats.iter().enumerate() {
                let r = Rect::new(rx + i as f32 * stat_w, ry(0.16), stat_w - 0.008, right.h * 0.137);
                rounded(ui, r, INNER);
                text_center(ui, label, r, 0.37 * scale, *color);
            }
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
        let per_page = ((available / (0.078 * scale)).floor() as usize).clamp(1, 8);
        self.roster_pages = total.div_ceil(per_page).max(1);
        self.roster_page = self.roster_page.min(self.roster_pages - 1);
        let row_h = available / per_page as f32;
        if sorted.is_empty() {
            text_center(ui, if self.show_history { "暂无可显示的成绩" } else { "等待选手加入" }, block(right, 0.38, 0.82, 0.033), 0.5 * scale, MUTED);
        }
        for (i, p) in sorted.iter().skip(self.roster_page * per_page).take(per_page).enumerate() {
            let yy = ry(0.38) + i as f32 * row_h;
            let is_me = p.id == self.player_id;
            let r = Rect::new(rx, yy, rw, row_h - 0.005);
            rounded(ui, r, if is_me { BORDER } else { INNER });
            let name = if is_me { format!("{}（我）", p.name) } else { p.name.clone() };
            text_left(ui, &name, rx + 0.009, yy + r.h * 0.5, 0.43 * scale, if is_me { ACCENT } else { WHITE }, name_w - 0.019);
            let own_local = if is_me && !p.submitted {
                history_record.and_then(|record| record.local_score.as_ref())
            } else {
                None
            };
            let (label, color) = if self.show_history {
                if p.submitted { ("已确认", GREEN) }
                else if own_local.is_some() { ("本地成绩", AMBER) }
                else { ("未记录", MUTED) }
            } else {
                player_status(p, reliable && !is_me)
            };
            text_left(ui, label, rx + name_w, yy + r.h * 0.5, 0.36 * scale, color, state_w - 0.01);
            if p.submitted || own_local.is_some() {
                let score = p.score.filter(|v| p.submitted && v.is_finite()).or_else(|| own_local.map(|s| s.score)).map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".to_owned());
                let acc = p.acc.filter(|v| p.submitted && v.is_finite()).or_else(|| own_local.map(|s| s.acc)).map(|v| format!("{v:.2}%")).unwrap_or_else(|| "—".to_owned());
                text_left(ui, &score, score_x, yy + r.h * 0.26, 0.40 * scale, WHITE, score_w - 0.006);
                text_left(ui, &acc, score_x, yy + r.h * 0.75, 0.32 * scale, MUTED, score_w - 0.006);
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
    fn bp_allows_only_eligible_unbanned_player() {
        let mut bp = BpView {
            status: "banning".into(), candidates: vec![RoomChart::default(); 6],
            players: vec![BpParticipant {id: "a".into(), name: "A".into()}, BpParticipant {id: "b".into(), name: "B".into()}],
            ..Default::default()
        };
        assert!(bp.can_ban("a"));
        assert!(!bp.can_ban("other"));
        bp.bans.push(BpBan {player_id: "a".into(), slot: 2});
        assert!(!bp.can_ban("a"));
        assert!(bp.can_ban("b"));
        assert!(bp.banned(2).is_some());
        bp.status = "awaiting_draw".into();
        assert!(!bp.can_ban("b"));
    }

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
    fn unknown_presence_is_not_offline() {
        let mut p = PlayerView { id: "me".into(), ready: true, ..Default::default() };
        assert_eq!(player_status(&p, false).0, "已就绪");
        assert!(!presence_reliable(&[p.clone()], "me", true));
        p.online = Some(false);
        assert_eq!(player_status(&p, false).0, "已就绪");
        assert_eq!(player_status(&p, true).0, "离线");
        assert!(!presence_reliable(&[p.clone()], "me", true));
        p.online = Some(true);
        assert!(presence_reliable(&[p.clone()], "me", true));
        p.submitted = true;
        p.online = Some(false);
        assert_eq!(player_status(&p, true).0, "已提交");
    }

    fn room(status: &str, round: i64, start_at: f64) -> RoomView {
        RoomView {
            status: status.to_owned(),
            round,
            start_at,
            chart: Some(RoomChart { id: serde_json::json!("chart"), name: "Round chart".to_owned(), ..Default::default() }),
            ..Default::default()
        }
    }

    #[test]
    fn resets_and_cancelled_countdowns_do_not_consume_rounds() {
        let mut history = RoundLog::default();
        history.observe(&room("waiting", 5, 0.));
        history.observe(&room("waiting", 6, 0.));
        assert_eq!(history.played_count(), 0);
        history.observe(&room("countdown", 7, 10000.));
        assert_eq!(history.current_sequence(), Some(1));
        history.observe(&room("waiting", 8, 0.));
        assert_eq!(history.records.len(), 0);
        history.observe(&room("playing", 9, 21000.));
        assert_eq!(history.current_sequence(), Some(1));
        history.observe(&room("finished", 9, 21000.));
        history.observe(&room("waiting", 10, 0.));
        history.observe(&room("countdown", 10, 40000.));
        assert_eq!(history.current_sequence(), Some(2));
        history.mark_started(2);
        assert_eq!(history.played_count(), 2);
    }

    #[test]
    fn recorded_scores_survive_room_reset_and_missing_snapshots() {
        let mut history = RoundLog::default();
        let mut state = room("playing", 13, 10000.);
        state.players = vec![PlayerView { id: "a".into(), submitted: true, score: Some(950000.), acc: Some(99.), ..Default::default() }];
        history.observe(&state);
        state.players[0].submitted = false;
        state.players[0].score = None;
        state.players[0].acc = None;
        state.status = "finished".into();
        history.observe(&state);
        history.observe(&room("waiting", 14, 0.));
        assert_eq!(history.records[0].players[0].score, Some(950000.));
        assert_eq!(history.records[0].players[0].acc, Some(99.));
        assert!(history.records[0].players[0].submitted);
        history.save_local(1, "b", "Player", PlayScore { score: 12345., ..Default::default() });
        assert_eq!(history.records[0].local_score.as_ref().unwrap().score, 12345.);
    }

    #[test]
    fn clock_uses_half_rtt_and_rejects_missing_timestamp() {
        let sent = Instant::now();
        let received = sent + std::time::Duration::from_millis(100);
        let sample = ClockSample { sent, received };
        let clock = RoomClock::from_sample(10000., sample).unwrap();
        assert_eq!(clock.rtt_ms, 100.);
        assert_eq!(clock.server_ms_at_receive, 10050.);
        assert!(RoomClock::from_sample(0., sample).is_none());
    }
}
