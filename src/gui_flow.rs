#[path = "gui_flow/copies.rs"]
mod copies;
#[path = "gui_flow/download.rs"]
mod download;
#[path = "gui_inspect.rs"]
mod inspect;
#[path = "gui_methods.rs"]
mod methods;
#[cfg(test)]
#[path = "gui_flow/random_state.rs"]
mod random_state;

use super::*;
use gui_cat::{Action, Motion};
use std::{cell::Cell, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryKind {
    Other,
    Model,
    Rule,
}

pub(super) struct HistoryEntry {
    pub(super) message: String,
    pub(super) kind: HistoryKind,
    pub(super) at: std::time::SystemTime,
}

#[derive(Default)]
pub(super) struct Flow {
    downloads: download::Downloads,
    inspect: inspect::Inspector,
    history: std::collections::VecDeque<HistoryEntry>,
    expanded: bool,
    selected: Option<usize>,
    route_selected: Option<usize>,
    route_preview: (u64, Option<(Action, std::time::Instant)>),
    relay: Cell<Relay>,
    motion: [std::cell::Cell<Option<Playback>>; 7],
    method_tab: methods::Tab,
    pub(super) smart: subtitle_crew::smart::Progress,
    pub(super) translation_counts: Option<(usize, usize, usize, usize)>,
    pub(super) preview_collapsed: bool,
    pub(super) repair_page: usize,
    pub(super) waiting_since: Option<std::time::Instant>,
    pub scan: usize,
    pub confirming: usize,
    pub translating: Option<&'static str>,
    pub batch: usize,
    progress: usize,
    pub retries: usize,
    pub reviewing: bool,
    pub(super) review_restart_needed: bool,
    pub(super) review_label: &'static str,
    pub(super) done: usize,
    pub(super) total: usize,
    previous: usize,
    pub failed: usize,
    pub stopped: bool,
    pub exported: Option<u64>,
    pub(super) export_details: bool,
    pub(super) exported_pending: Option<(u64, usize)>,
    pub dialog: Option<(usize, &'static str)>,
    pub error: Option<String>,
    pub(super) message_open: bool,
    pub(super) error_station: Option<usize>,
    pub(super) last_station: Option<usize>,
}

#[derive(Clone, Copy)]
struct Playback {
    retry_seen: usize,
    motion: Motion,
    since: std::time::Instant,
}

#[derive(Clone, Copy, Default)]
struct Relay {
    station: usize,
    flight: Option<(usize, usize, u64, Instant)>,
}

impl Relay {
    fn advance(self, to: usize) -> Self {
        if self.station == to {
            return self;
        }
        let sequence = self.flight.map_or(1, |f| f.2 + 1);
        Self {
            station: to,
            flight: (to > self.station).then(|| (self.station, to, sequence, Instant::now())),
        }
    }
}

enum StationState {
    Inactive,
    Ready,
    Running,
    Finished,
    Failed,
}

fn is_retry(label: &str) -> bool {
    label.contains("重試") || matches!(label, "補譯未翻句" | "再次補譯未翻句")
}

impl Flow {
    pub(super) fn start_station(&mut self, station: usize) {
        self.last_station = Some(station);
        self.relay.set(self.relay.get().advance(station));
    }

    pub(super) fn technical_checked(&self) {
        // 技術全檢同步完成，交棒經過刺蝟，不延後開啟終審。
        self.relay.set(self.relay.get().advance(5));
    }

    fn preview_action(&mut self, action: Action) {
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_CREW_PREVIEW {action:?}");
        }
        self.route_preview.0 = self.route_preview.0.wrapping_add(1);
        self.route_preview.1 = Some((action, std::time::Instant::now()));
    }

    fn station_motion(&self, station: usize, state: StationState) -> Motion {
        use Motion::{Frozen, Live, Still};
        use StationState::*;
        let now = std::time::Instant::now();
        let player = &self.motion[station];
        let previous = player.get();
        let last = previous.map_or(Still, |p| p.motion);
        let running = matches!(
            last,
            Live(
                Action::Start | Action::Wait | Action::Work | Action::Retry,
                _
            )
        );
        let mut retry_seen = previous.map_or(0, |p| p.retry_seen);
        let next = match state {
            Inactive => Still,
            Ready => Live(Action::Idle, 0),
            Failed => Live(Action::Error, 0),
            Finished
                if running
                    || last == Live(Action::Done, 0)
                    || (station == 6 && last == Live(Action::Idle, 0)) =>
            {
                Live(Action::Done, 0)
            }
            Finished => Frozen(Action::Done),
            Running if self.waiting_since.is_some() && self.last_station == Some(station) => {
                Live(Action::Wait, 0)
            }
            Running
                if station == 2
                    && self.translating.is_some_and(is_retry)
                    && (retry_seen != self.retries
                        || last == Live(Action::Retry, self.retries)) =>
            {
                retry_seen = self.retries;
                Live(Action::Retry, self.retries)
            }
            Running if running && last != Live(Action::Start, 0) => Live(Action::Work, 0),
            Running => Live(Action::Start, 0),
        };
        // GPUI drops element state when a panel is hidden. Keep one-shot
        // deadlines outside the element so reopening cannot restart them.
        if let Some(old) = previous.filter(|p| p.motion == next) {
            if now.duration_since(old.since) >= gui_cat::STATION_DURATION {
                return match next {
                    Live(Action::Idle, _) => Still,
                    Live(action @ (Action::Done | Action::Error), _) => Frozen(action),
                    Live(Action::Start | Action::Retry, _) => Live(Action::Work, 0),
                    _ => next,
                };
            }
        } else {
            player.set(Some(Playback {
                retry_seen,
                motion: next,
                since: now,
            }));
        }
        next
    }

    pub fn smart_progress(&mut self, progress: &subtitle_crew::smart::Progress) {
        if progress.total > 0 {
            self.start_station(3);
            self.log_kind(
                HistoryKind::Other,
                format!(
                    "智慧審校 · 已處理 {}/{} 句，提出 {} 項建議，失敗 {} 句",
                    progress.completed, progress.total, progress.proposed, progress.failed
                ),
            );
        }
        self.smart = progress.clone();
    }

    pub fn begin(&mut self) {
        *self = Self {
            downloads: std::mem::take(&mut self.downloads),
            history: std::mem::take(&mut self.history),
            expanded: self.expanded,
            relay: Cell::new(Relay {
                station: self.relay.get().station,
                ..Relay::default()
            }),
            exported: self.exported,
            exported_pending: self.exported_pending,
            review_restart_needed: self.review_restart_needed,
            repair_page: self.repair_page,
            ..Default::default()
        };
    }

    pub fn log(&mut self, msg: impl Into<String>) {
        self.log_kind(HistoryKind::Other, msg);
    }
    pub(super) fn log_kind(&mut self, kind: HistoryKind, msg: impl Into<String>) {
        let msg = msg.into();
        if !self
            .history
            .front()
            .is_some_and(|entry| entry.message == msg && entry.kind == kind)
        {
            self.history.push_front(HistoryEntry {
                message: msg,
                kind,
                at: std::time::SystemTime::now(),
            });
            self.history.truncate(80);
        }
    }
    pub fn review(&mut self, label: &'static str, done: usize, total: usize) {
        self.start_station(3);
        let kind = match label {
            "審校" | "核對原意" => HistoryKind::Model,
            _ => HistoryKind::Other,
        };
        self.log_kind(
            kind,
            if total == 0 {
                label.to_string()
            } else {
                format!("{label} · 已處理 {done}/{total} 組")
            },
        );
        self.reviewing = true;
        self.review_label = label;
        self.done = done;
        self.total = total;
        self.stopped = false;
    }

    pub fn finish_review(&mut self, stopped: bool, failed: usize) {
        self.reviewing = false;
        self.stopped = stopped;
        self.failed = failed;
        self.log(format!(
            "{} · 已處理 {} 組，{} 組出錯",
            if stopped {
                "停止審校"
            } else {
                "審校結束"
            },
            self.done,
            failed
        ));
        if !stopped {
            self.total = self.done;
        }
    }

    // Automatic review follows each translated batch. Never treat a batch as the whole film.
    pub fn update(&mut self, label: &'static str, done: usize, total: usize, review: bool) {
        if review {
            self.review(label, self.previous + done, self.previous + total);
        } else {
            self.start_station(2);
            self.log_kind(
                match label {
                    "混合初翻"
                    | "正在初譯"
                    | "補譯未翻句"
                    | "再次補譯未翻句"
                    | "準備譯法選項"
                    | "重試本批未翻句"
                    | "補救初譯"
                    | "校訂草稿"
                    | "比較兩份譯文" => HistoryKind::Model,
                    "檢查譯文" => HistoryKind::Rule,
                    _ => HistoryKind::Other,
                },
                if total == 0 {
                    label.to_string()
                } else {
                    format!("{label} · 本批 {total} 句")
                },
            );
            self.previous = self.done;
            self.reviewing = false;
            self.translating = Some(label);
            self.batch = total;
            self.progress = done;
            if is_retry(label) {
                self.retries += 1;
            }
        }
    }
}

pub(super) struct FlowText {
    pub translation: &'static str,
    pub review: &'static str,
    pub translation_detail: &'static str,
    pub review_detail: &'static str,
    pub smart: bool,
    pub review_off: bool,
}

pub(super) fn flow_text(
    settings: &subtitle_crew::model::AdvancedSettings,
    mode: subtitle_crew::model::Mode,
) -> FlowText {
    use subtitle_crew::engine::FlowRoute;
    let route = subtitle_crew::engine::flow_route(settings);
    let (translation, translation_detail, review, review_detail) = match route {
        FlowRoute::PerBatch => {
            let (name, detail) = if subtitle_crew::engine::compares_draft(settings, mode) {
                ("初譯與比對", "逐批校訂，候選比對通過才更新初稿")
            } else {
                ("初譯", "快速初譯，略過草稿比對")
            };
            (name, detail, "逐組審校", "每批翻完逐組審校，建議由你決定")
        }
        FlowRoute::Smart => (
            "初譯",
            "先完成初譯，略過草稿比對",
            "智慧審校",
            "初譯完成後智慧審校；存檔重開後設定及內容不變可接續未完成部分，受修改影響者須重驗",
        ),
        FlowRoute::Story => ("翻譯", "依舊品質流程翻譯", "故事審校", "依故事分析結果審校"),
        FlowRoute::Legacy => ("翻譯", "依原有設定翻譯", "審校", "依原有設定審校"),
    };
    let (translation, translation_detail) = if settings.hybrid_draft {
        (
            "混合初翻",
            "原版 llm-subtrans 初翻；失敗時停止，之後由小隊審校",
        )
    } else {
        (translation, translation_detail)
    };
    let strategy = subtitle_crew::engine::review_strategy(mode);
    let (review, review_detail) = match (route, strategy) {
        (FlowRoute::Smart | FlowRoute::Story, _) => (review, review_detail),
        (_, subtitle_crew::qa::ai::Strategy::Off) => ("略過審校", "目前未啟用逐組審校"),
        (_, subtitle_crew::qa::ai::Strategy::Manual) => {
            ("自選句審校", "由你選句送審，建議由人決定")
        }
        (_, subtitle_crew::qa::ai::Strategy::Risk) => {
            ("風險審校", "挑選有風險的組別，建議由你決定")
        }
        (_, subtitle_crew::qa::ai::Strategy::Smart) => {
            ("抽樣審校", "挑選有風險的組別並抽樣，建議由你決定")
        }
        (_, subtitle_crew::qa::ai::Strategy::Full) => (review, review_detail),
    };
    FlowText {
        translation,
        review,
        translation_detail,
        review_detail,
        smart: route == FlowRoute::Smart,
        review_off: !matches!(route, FlowRoute::Smart | FlowRoute::Story)
            && strategy == subtitle_crew::qa::ai::Strategy::Off,
    }
}

fn flow_status(
    flow: &Flow,
    running: bool,
    saved: bool,
    review_done: bool,
    review_incomplete: bool,
) -> &'static str {
    if running {
        "● 進行中"
    } else if flow.stopped {
        "● 已取消，進度已保留"
    } else if flow.error.is_some() {
        "● 系統錯誤"
    } else if review_incomplete {
        "● 審校未完成"
    } else if saved {
        "● 已存檔"
    } else if review_done {
        "● 審校完成"
    } else {
        "● 尚未開始"
    }
}

fn workbench_review_value(
    active_review: bool,
    failed: bool,
    incomplete: bool,
    manual: bool,
    progress: String,
) -> String {
    if active_review {
        progress
    } else if failed {
        "系統錯誤".into()
    } else if incomplete {
        "未完成".into()
    } else if manual {
        "待人工確認".into()
    } else {
        progress
    }
}

pub(super) fn final_step_text(
    new_case: bool,
    saved: bool,
    all_passed: bool,
) -> (&'static str, &'static str, &'static str) {
    if new_case && !saved {
        if all_passed {
            ("匯出副本", "SRT 或 ASS", "正式匯出 SRT 或 ASS")
        } else {
            ("終審與匯出", "可選看終審", "集中終審可查看有疑點的句子")
        }
    } else {
        ("儲存", "另存新檔", "儲存字幕")
    }
}

fn branch_status(seen: bool, done: usize, count: usize) -> String {
    if count > 0 {
        format!("{done}/{count}")
    } else if seen {
        "未派工".into()
    } else {
        "等待".into()
    }
}

const VOICE_RULE: &str =
    "橘皮會在翻譯前後精簡連續長音，例如把「啊啊啊啊啊」寫成「啊——！」。保留台詞、原文檔和時間軸。";

const ROUTE_DETAILS: [[&str; 4]; 7] = [
    [
        "外掛 SRT、影片內嵌字幕，或從所選音軌辨識出的字幕。",
        "音訊或沒有字幕的影片都先選軌聽寫。影片有文字字幕時會先讀取字幕，也可改用音軌聽寫。",
        "在左邊看字幕來源和前幾句。語音辨識可能聽錯，請先核對原文。圖片字幕可改用外掛 SRT。",
        "聽寫後可直接翻譯，或只複聽待確認的句子。校對完成可匯出 TXT、SRT，也能用校對稿翻譯。",
    ],
    [
        "整份原文、你提供的詞表，以及你選擇使用的影片介紹。",
        "小隊分段找人名、地名和常出現的稱呼，把同一個名字的不同譯法放在一起。",
        "對照名字出現的原句。已有指定譯名就優先使用，還拿不準的會標出來。",
        "新案會接著翻譯，等終審再一起決定有疑問的譯名。舊進度若停在這裡，請先核對名詞。",
    ],
    [
        "還沒翻的原文、前後文、指定譯名和你的翻譯要求。",
        "把相鄰的字幕分成小批，交給模型翻成繁中。每句都依原編號放回去，不移動出現時間。",
        "程式核對編號、語言和指定用詞。回覆有缺漏時會重試，必要時拆成更小批。",
        "已完成的句子會保留。逐批審校時，小隊會在初譯和審校之間來回，直到最後一批。",
    ],
    [
        "原句、目前譯文、前後幾句和詞表。",
        "檢查有沒有漏掉否定、數字或說話的語氣。例如「可能」被翻成「一定」，意思就變了。",
        "先按風險分組，預檢命中會提高低風險；中高風險再修正或仔細核對。比較兩個版本時會交換順序再看一次。",
        "到「逐句對照」看建議和理由。建議仍要由你決定。審校中斷可接著審，不必重翻整片。",
    ],
    [
        "開檔時保存的原文和時間，還有準備匯出的繁中副本。",
        "進入集中終審時，程式逐句比對編號、時間和格式，再檢查有沒有漏譯、用詞不一致或來不及讀的地方。",
        "每行最多 16 字、每句最多兩行、每秒最多 9 字。超過會標記提醒，不會自動縮寫、重翻或移動時間。",
        "在終審看問題清單。改過字幕要再檢查，原本時間太短也會另外標出。",
    ],
    [
        "原文、譯文、待定詞、審校建議和檢查結果。",
        "一頁列出有疑點的句子，同類的合成一題。綠色是現在會匯出的譯文，點「目前譯文」或「AI 建議」就選好，也可以自己改。沒有疑點的句子不用按。",
        "AI 在背景重讀沒標疑點的句子，可疑的放進「優先抽查」，選看就好，不影響匯出。盲審先對照原文與前後句，再看評語。看片時抽查密集對話和轉折。",
        "隨時可以正式匯出 SRT 或 ASS，沒確認的照綠色譯文，並註明句數。還沒有譯文的句子要先補上。沒有疑點不代表一定正確。",
    ],
    [
        "目前這一版繁中字幕，以及新案的終審決定。",
        "「一鍵存 SRT」把繁中字幕存到原檔或進度檔旁，保留原時間。按「字幕樣式與 ASS」可選顏色、位置和雙語，時間四捨五入到 0.01 秒。繁中字形整理只套用在副本，保護「違背」不被誤轉成「違揹」；畫面字卡另外存。",
        "匯出時會核對時間軸和缺譯，並記下還有幾句未確認。若要保留稽核紀錄，可另做評讀與看片，舊進度沿用原本的另存方式。",
        "寫入成功後會顯示已正式匯出。想保留編輯紀錄，請另存進度。",
    ],
];

fn names_station_skipped(
    loaded: bool,
    names_enabled: bool,
    step: usize,
    scanned: usize,
    complete: bool,
) -> bool {
    loaded && (!names_enabled || step > 2) && scanned == 0 && !complete
}

fn route_live_station(step: usize, needs_final_review: bool, reviewing: bool) -> usize {
    if reviewing {
        return 3;
    }
    match step {
        0 | 1 => 0,
        2 => 1,
        3 => 2,
        4 | 5 => 3,
        _ if needs_final_review => 5,
        _ => 6,
    }
}

fn next_relay_station(live: usize, labels: &[&str; 7], pending: usize) -> Option<usize> {
    if live == 3 && pending > 0 {
        return Some(2);
    }
    (live + 1..labels.len()).find(|&i| !matches!(labels[i], "略過" | "未派工" | "完成" | "已檢查"))
}

#[test]
fn next_relay_station_tracks_skips_and_per_batch_review() {
    let mut labels = ["待處理"; 7];
    assert_eq!(next_relay_station(2, &labels, 10), Some(3));
    labels[3] = "略過";
    assert_eq!(next_relay_station(2, &labels, 10), Some(4));
    labels[4] = "略過";
    labels[5] = "略過";
    assert_eq!(next_relay_station(2, &labels, 10), Some(6));
    assert_eq!(next_relay_station(3, &labels, 1), Some(2));
    assert_eq!(next_relay_station(6, &labels, 0), None);
}

fn station_is_working(station: usize, working: Option<usize>, status: &str) -> bool {
    working == Some(station) && matches!(status, "目前" | "進行中")
}

#[test]
fn station_clips_follow_events_without_replaying_on_resume() {
    use Motion::{Frozen, Live, Still};
    use StationState::*;
    let mut f = Flow::default();
    let expire = |flow: &Flow| {
        let mut player = flow.motion[2].get().unwrap();
        player.since -= gui_cat::STATION_DURATION;
        flow.motion[2].set(Some(player));
    };
    assert_eq!(f.station_motion(2, Finished), Frozen(Action::Done));
    assert_eq!(f.station_motion(2, Inactive), Still);
    assert_eq!(f.station_motion(2, Finished), Frozen(Action::Done));
    assert_eq!(f.station_motion(2, Ready), Live(Action::Idle, 0));
    expire(&f);
    assert_eq!(f.station_motion(2, Ready), Still);
    f.update("正在初譯", 0, 3, false);
    assert_eq!(f.station_motion(2, Running), Live(Action::Start, 0));
    expire(&f);
    assert_eq!(f.station_motion(2, Running), Live(Action::Work, 0));
    f.waiting_since = Some(std::time::Instant::now());
    assert_eq!(f.station_motion(2, Running), Live(Action::Wait, 0));
    f.waiting_since = None;
    assert_eq!(f.station_motion(2, Running), Live(Action::Work, 0));
    for n in 1..=2 {
        f.update("拆批重試", 0, 3, false);
        assert_eq!(f.station_motion(2, Running), Live(Action::Retry, n));
    }
    f.waiting_since = Some(std::time::Instant::now());
    assert_eq!(f.station_motion(2, Running), Live(Action::Wait, 0));
    f.waiting_since = None;
    assert_eq!(f.station_motion(2, Running), Live(Action::Work, 0));
    assert_eq!(f.station_motion(2, Running), Live(Action::Work, 0));
    assert_eq!(f.station_motion(2, Failed), Live(Action::Error, 0));
    expire(&f);
    assert_eq!(f.station_motion(2, Failed), Frozen(Action::Error));
    f.begin();
    assert_eq!(f.station_motion(2, Running), Live(Action::Start, 0));
    assert_eq!(f.station_motion(2, Finished), Live(Action::Done, 0));
    expire(&f);
    for (action, _) in gui_cat::ACTIONS {
        f.preview_action(action);
        assert_eq!(f.station_motion(2, Finished), Frozen(Action::Done));
        assert_eq!((f.last_station, f.progress, f.retries), (None, 0, 0));
    }
}

#[test]
fn relay_tracks_events_not_previews_or_retries() {
    let mut flow = Flow::default();
    flow.start_station(1);
    assert_eq!(flow.relay.get().flight.map(|f| (f.0, f.1)), Some((0, 1)));
    flow.update("正在初譯", 0, 2, false);
    let flight = flow.relay.get().flight.unwrap();
    assert_eq!((flight.0, flight.1), (1, 2));
    flow.update("補譯未翻句", 0, 1, false);
    flow.preview_action(Action::Done);
    assert_eq!(flow.relay.get().flight, Some(flight));
    flow.review("審校", 0, 1);
    assert_eq!(flow.relay.get().flight.map(|f| (f.0, f.1)), Some((2, 3)));
    flow.update("正在初譯", 0, 1, false);
    assert!(flow.relay.get().flight.is_none());
    flow.review("審校", 1, 1);
    flow.technical_checked();
    let checked = flow.relay.get().flight.unwrap();
    assert_eq!((checked.0, checked.1), (3, 5));
    flow.technical_checked();
    assert_eq!(flow.relay.get().flight, Some(checked));
    flow.begin();
    assert!(flow.relay.get().flight.is_none());
}

#[test]
fn station_retry_sequence_resets_for_each_job() {
    let mut flow = Flow::default();
    for _ in 0..2 {
        flow.begin();
        flow.update("重試本批未翻句", 0, 1, false);
        assert_eq!(
            flow.station_motion(2, StationState::Running),
            Motion::Live(Action::Retry, 1)
        );
        flow.station_motion(2, StationState::Failed);
    }
}

#[test]
fn station_motion_follows_work_and_keeps_other_statuses_still() {
    assert!(station_is_working(0, Some(0), "進行中"));
    assert!(station_is_working(2, Some(2), "目前"));
    assert!(!station_is_working(2, None, "目前"));
    assert!(!station_is_working(2, Some(3), "目前"));
    for status in ["完成", "略過", "系統錯誤", "已停止"] {
        assert!(!station_is_working(2, Some(2), status));
    }
}

#[test]
fn name_skip_matches_station_status() {
    assert!(names_station_skipped(true, false, 1, 0, false));
    assert!(names_station_skipped(true, true, 3, 0, false));
    assert!(!names_station_skipped(false, false, 3, 0, false));
    assert!(!names_station_skipped(true, true, 2, 0, false));
    assert!(!names_station_skipped(true, false, 3, 1, false));
    assert!(!names_station_skipped(true, false, 3, 0, true));
}

#[test]
fn route_station_follows_actual_journey_without_inventing_final_review() {
    assert_eq!(
        (0..=6)
            .map(|step| route_live_station(step, false, false))
            .collect::<Vec<_>>(),
        [0, 0, 1, 2, 3, 3, 6]
    );
    assert_eq!(route_live_station(6, true, false), 5);
    assert_eq!(route_live_station(6, false, false), 6);
    assert_eq!(route_live_station(3, true, true), 3);
}

fn review_station_complete(
    pending: usize,
    review_off: bool,
    active: bool,
    stopped: bool,
    failed: bool,
    counted_complete: bool,
) -> bool {
    pending == 0 && !review_off && !active && !stopped && !failed && counted_complete
}

#[test]
fn review_completion_requires_all_translation_and_enabled_review() {
    assert!(review_station_complete(0, false, false, false, false, true));
    assert!(!review_station_complete(
        1, false, false, false, false, true
    ));
    assert!(!review_station_complete(0, true, false, false, false, true));
    assert!(!review_station_complete(0, true, true, false, false, true));
    assert!(!review_station_complete(0, false, false, false, true, true));
}

#[allow(clippy::too_many_arguments)]
fn review_station_status(
    reviewing: bool,
    active: bool,
    seen: bool,
    finished: bool,
    failed: bool,
    stopped: bool,
    complete: bool,
    incomplete: bool,
    manual: bool,
) -> &'static str {
    if reviewing {
        "進行中"
    } else if stopped {
        "已停止"
    } else if failed && !active {
        "系統錯誤"
    } else if incomplete && !active {
        "審校未完成"
    } else if complete {
        if manual {
            "待人工確認"
        } else {
            "完成"
        }
    } else if !seen && finished {
        "未派工"
    } else {
        "待處理"
    }
}

fn current_station_failed(
    active: bool,
    station: usize,
    live: usize,
    error_station: Option<usize>,
    error: bool,
) -> bool {
    !active && error && station == error_station.unwrap_or(live)
}

#[test]
fn review_station_failure_and_completion_are_distinct() {
    assert_eq!(
        review_station_status(true, true, true, true, true, false, false, true, true),
        "進行中"
    );
    assert_eq!(
        review_station_status(false, false, true, true, true, false, true, true, true),
        "系統錯誤"
    );
    assert_eq!(
        review_station_status(false, false, true, true, true, true, true, true, true),
        "已停止"
    );
    assert_eq!(
        review_station_status(false, false, true, true, false, false, true, false, false),
        "完成"
    );
    assert_eq!(
        review_station_status(false, false, true, true, false, false, true, false, true),
        "待人工確認"
    );
    assert_eq!(
        review_station_status(false, false, true, true, false, false, false, true, false),
        "審校未完成"
    );
    assert_eq!(
        review_station_status(false, false, false, true, false, false, false, false, false),
        "未派工"
    );
    assert_eq!(
        review_station_status(false, false, false, false, false, false, false, false, false),
        "待處理"
    );
    assert_eq!(
        review_station_status(false, true, true, false, true, false, false, true, true),
        "待處理"
    );
    assert!(!current_station_failed(true, 2, 2, Some(2), true));
    assert!(current_station_failed(false, 2, 2, Some(2), true));
    assert!(!current_station_failed(false, 2, 2, Some(3), true));
    assert!(current_station_failed(false, 3, 2, Some(3), true));
    assert!(!current_station_failed(false, 3, 3, Some(3), false));
}

fn saved_review_status(
    active: bool,
    incomplete: bool,
    stopped: bool,
    error: bool,
    seen_event: bool,
    units: &[qa::session::UnitResult],
) -> Option<&'static str> {
    if active || incomplete || stopped || error || seen_event || units.is_empty() {
        None
    } else if units.iter().any(|unit| !unit.pending.is_empty()) {
        Some("待人工確認")
    } else {
        Some("有審校紀錄")
    }
}

#[test]
fn saved_review_status_distinguishes_pending_and_live_work() {
    let mut unit = qa::session::UnitResult {
        ids: vec![1],
        prompt: String::new(),
        model: String::new(),
        succeeded: true,
        audit: vec![],
        pending: vec![],
        suggestions: vec![],
    };
    assert_eq!(
        saved_review_status(false, false, false, false, false, &[unit.clone()]),
        Some("有審校紀錄")
    );
    unit.pending.push(1);
    assert_eq!(
        saved_review_status(false, false, false, false, false, &[unit.clone()]),
        Some("待人工確認")
    );
    assert_eq!(
        saved_review_status(true, false, false, false, false, &[unit.clone()]),
        None
    );
    assert_eq!(
        saved_review_status(false, true, false, false, false, &[unit.clone()]),
        None
    );
    assert_eq!(
        saved_review_status(false, false, false, false, true, &[unit]),
        None
    );
    assert_eq!(
        saved_review_status(false, false, false, false, false, &[]),
        None
    );
}

struct RelayView {
    titles: [&'static str; 7],
    status: [&'static str; 7],
    live: usize,
    strip: Div,
    motions: [Motion; 7],
    can_preview: bool,
}

/// 列出仍沒審成的字幕和最後一次失敗的原因。
pub(super) fn unreviewed_reasons(project: &Project) -> Vec<String> {
    let routes = project
        .smart_checkpoint
        .as_ref()
        .and_then(|saved| saved["outcome"]["routes"].as_object());
    let handed_over = |id: usize| {
        project
            .review_session
            .units
            .iter()
            .any(|unit| unit.needs_retry() && unit.pending.contains(&id))
    };
    project
        .cues
        .iter()
        .filter(|cue| !cue.locked && !cue.translation.trim().is_empty())
        .filter(|cue| match routes {
            Some(routes) => !routes.contains_key(&cue.id.to_string()),
            None => handed_over(cue.id),
        })
        .filter_map(|cue| {
            project
                .failure_diagnostics
                .iter()
                .rev()
                .find(|d| d.cue_id == Some(cue.id))
                .map(|d| format!("字幕 #{}　{}", cue.id, d.cause()))
        })
        .collect()
}

#[test]
fn unreviewed_reasons_name_only_cues_that_still_lack_a_review() {
    use subtitle_crew::diagnostics::FailureDiagnostic;
    let mut project = Project {
        cues: (1..=3)
            .map(|id| subtitle_crew::model::Cue {
                id,
                translation: "譯文".into(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    for (id, stage, error) in [
        (1, "smart_screening", "Request failed"),
        (2, "smart_screening", "Request failed"),
        (2, "smart_editing", "Invalid translation response"),
    ] {
        project
            .failure_diagnostics
            .push(FailureDiagnostic::new(Some(id), stage, 1, error, false));
    }
    assert!(unreviewed_reasons(&project).is_empty());
    let expected = ["字幕 #2　智慧審校修訂：模型回覆格式不符合要求"];
    project.smart_checkpoint =
        Some(serde_json::json!({"outcome":{"routes":{"1":"low","3":"low"}}}));
    assert_eq!(unreviewed_reasons(&project), expected);
    project.smart_checkpoint = None;
    project
        .review_session
        .record(subtitle_crew::qa::session::UnitResult {
            ids: vec![2],
            prompt: String::new(),
            model: String::new(),
            audit: vec![],
            pending: vec![2],
            succeeded: false,
            suggestions: vec![],
        });
    assert_eq!(unreviewed_reasons(&project), expected);
}

impl Studio {
    pub(super) fn review_system_error(&self) -> bool {
        let flow = &self.flow;
        flow.failed > 0
            || flow.smart.failed > 0
            || (flow.error_station == Some(3) && flow.error.is_some())
            || self.saved_review_error().is_some()
    }

    fn saved_review_error(&self) -> Option<&'static str> {
        if self.project.settings.advanced.review_v11 {
            return None;
        }
        self.project
            .review_session
            .units
            .iter()
            .rev()
            .find_map(|unit| {
                if !unit.needs_retry()
                    || !unit.ids.iter().any(|id| {
                        self.project
                            .cues
                            .iter()
                            .any(|cue| cue.id == *id && !cue.locked)
                    })
                {
                    return None;
                }
                unit.audit
                    .iter()
                    .find(|audit| audit.stage == "review")
                    .map(|audit| inspect::audit_label(&audit.stage, &audit.code))
            })
    }

    fn flow_message_trigger(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("flow_message_tip")
            .cursor_pointer()
            .text_sm()
            .text_color(rgb(0xad452a))
            .child(if self.flow.message_open {
                "收合詳細訊息 ▴"
            } else {
                "查看詳細訊息 ▾"
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.flow.message_open = !this.flow.message_open;
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    eprintln!(
                        "SMOKE_FLOW_MESSAGE {}",
                        if this.flow.message_open {
                            "open"
                        } else {
                            "closed"
                        }
                    );
                }
                cx.notify();
            }))
    }

    fn flow_message_details(
        &self,
        review_failed: bool,
        review_incomplete: bool,
        issues: usize,
    ) -> impl IntoElement {
        let saved_error = self.saved_review_error();
        let error = self.flow.error.as_deref().or(saved_error).or_else(|| {
            if review_failed {
                Some("審校工作出錯。可先檢查模型服務，再接續審校。")
            } else {
                review_incomplete.then_some("上次審校尚未完成，進度已保留。可以接續審校。")
            }
        });
        let reasons = unreviewed_reasons(&self.project);
        let more = reasons.len().saturating_sub(5);
        div()
            .id("flow_message_detail")
            .flex_shrink_0()
            .max_h(px(80.))
            .overflow_y_scroll()
            .rounded_md()
            .bg(rgb(0xfff8ef))
            .p_2()
            .text_sm()
            .when_some(error, |detail, error| {
                detail.child(div().child(error.to_owned()))
            })
            .children(reasons.into_iter().take(5))
            .when(more > 0, |detail| {
                detail.child(format!("另有 {more} 句，請看「批次紀錄」"))
            })
            .when(
                review_failed && self.flow.error.is_none() && saved_error.is_some(),
                |detail| detail.child(div().child("進度已保留。請接續審校未完成的部分。")),
            )
            .when(issues > 0, |detail| {
                detail.child(div().child(format!(
                    "有 {issues} 句待人工確認。請對照原文或審校建議，再決定要保留或修改譯文。"
                )))
            })
    }

    fn final_review_status(&self, all_passed: bool) -> &'static str {
        if all_passed {
            "疑點已確認"
        } else if self
            .final_resume
            .as_ref()
            .is_some_and(|r| r.revision == self.revision)
        {
            "終審中"
        } else {
            "待終審"
        }
    }

    fn relay_view(
        &self,
        step: usize,
        pending: usize,
        issues: usize,
        inspect_route: bool,
        final_passed: bool,
        cx: &mut Context<Self>,
    ) -> RelayView {
        let f = &self.flow;
        let loading = self.file_loading.is_some();
        let repairing = self.repair_visible();
        let route = flow_text(&self.project.settings.advanced, self.mode);
        let saved = self.current_export().is_some();
        let new_case = self.project.original_baseline.is_some();
        let all_passed = step == 6 && new_case && (final_passed || self.final_ready());
        let checked_copy = self.final_review.is_some()
            || self
                .final_resume
                .as_ref()
                .is_some_and(|r| r.revision == self.revision);
        let skipped_final = saved
            && !checked_copy
            && f.exported_pending
                .is_some_and(|(revision, count)| revision == self.revision && count == 0);
        let stopping = self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed));
        let active = (self.starting || self.cancel.is_some()) && !f.stopped && !stopping;
        let fallback = route_live_station(
            step,
            new_case && !saved && !all_passed,
            active && f.reviewing,
        );
        let saving = f.dialog.is_some_and(|(station, _)| station == 6);
        let live = if saving {
            6
        } else if repairing {
            2
        } else if loading || step <= 1 {
            0
        } else if active || stopping || f.stopped {
            f.last_station.unwrap_or(0)
        } else if let Some(failed) = f.error_station.filter(|_| f.error.is_some()) {
            failed
        } else if fallback == 5 && !checked_copy {
            4
        } else {
            fallback
        };
        let loaded = !self.project.cues.is_empty();
        let names_enabled = self.project.settings.advanced.review_v9
            || self.project.settings.advanced.v11.quality > 0;
        let names_skipped = names_station_skipped(
            loaded,
            names_enabled,
            step,
            self.project.glossary.scanned,
            self.project.glossary.complete,
        );
        let review_seen =
            f.total > 0 || f.smart.total > 0 || !self.project.review_session.units.is_empty();
        let review_incomplete = self.review_incomplete();
        let review_failed = self.review_system_error();
        let manual = issues > 0 && !all_passed;
        let saved_review = saved_review_status(
            active,
            review_incomplete,
            f.stopped,
            f.error.is_some(),
            f.total > 0 || f.smart.total > 0,
            &self.project.review_session.units,
        );
        let titles = [
            "讀取字幕",
            "整理名詞",
            if self.project.settings.advanced.hybrid_draft {
                "混合初翻"
            } else {
                "分批初譯"
            },
            "審校複核",
            "技術全檢",
            "集中終審",
            "匯出副本",
        ];
        let working = if saving {
            Some(6)
        } else if loading && !stopping {
            Some(0)
        } else {
            f.last_station.filter(|&station| active && station == live)
        };
        let can_preview = !active
            && !stopping
            && !f.stopped
            && !loading
            && f.dialog.is_none()
            && f.error.is_none()
            && !review_failed
            && !review_incomplete;
        let preview = f.route_preview.1.and_then(|(action, started)| {
            (can_preview && started.elapsed() < gui_cat::STATION_DURATION)
                .then_some(Motion::Preview(action, f.route_preview.0))
        });
        let mut status = [""; 7];
        let mut completed = [false; 7];
        let motions = std::array::from_fn(|i| {
            let complete = match i {
                0 => loaded,
                1 => self.project.glossary.complete,
                2 => {
                    !self.project.cues.is_empty()
                        && (pending == 0 || (step == 3 && self.repair_ready()))
                }
                3 => review_station_complete(
                    pending,
                    route.review_off,
                    active,
                    f.stopped,
                    f.error.is_some() || f.failed > 0 || f.smart.failed > 0 || review_incomplete,
                    if route.smart {
                        f.smart.total > 0 && f.smart.completed == f.smart.total
                    } else {
                        f.total > 0 && f.done >= f.total
                    },
                ),
                4 => new_case && (saved || checked_copy),
                5 => new_case && (all_passed || (saved && self.unconfirmed_count() == 0)),
                6 => saved,
                _ => false,
            };
            let skipped = loaded
                && (((i == 4 || i == 5) && !new_case)
                    || (i == 5 && skipped_final)
                    || (i == 1 && names_skipped)
                    || (i == 3 && route.review_off && !(active && f.reviewing)));
            let review_status = review_station_status(
                active && f.reviewing,
                active,
                review_seen,
                !active && pending == 0 && step >= 5,
                review_failed,
                review_seen && f.stopped,
                complete,
                review_incomplete,
                manual,
            );
            let review_override = if i == 3 && !skipped {
                saved_review.or(match review_status {
                    "進行中" | "系統錯誤" | "審校未完成" | "待人工確認" | "已停止" => {
                        Some(review_status)
                    }
                    "未派工" if !skipped => Some(review_status),
                    _ => None,
                })
            } else {
                None
            };
            let value = if working == Some(i) && !skipped {
                "進行中"
            } else if saved && i == 3 && review_override == Some("待人工確認") {
                "可選看"
            } else if let Some(status) = review_override {
                status
            } else if skipped {
                "略過"
            } else if i == live && f.stopped {
                "已停止"
            } else if current_station_failed(active, i, live, f.error_station, f.error.is_some()) {
                "系統錯誤"
            } else if complete {
                "完成"
            } else if repairing && i == 2 {
                "補翻"
            } else if new_case && step == 6 && !saved && i == 4 {
                "待終審檢查"
            } else if new_case && step == 6 && !saved && i == 5 {
                if checked_copy {
                    "終審中"
                } else {
                    "待終審"
                }
            } else if new_case && saved && i == 5 {
                "有未確認"
            } else if i == live {
                "目前"
            } else {
                "待處理"
            };
            let checked = matches!(value, "完成" | "已檢查");
            let state = if stopping || f.stopped || value == "已停止" {
                StationState::Inactive
            } else if value == "系統錯誤" {
                StationState::Failed
            } else if station_is_working(i, working, value) {
                StationState::Running
            } else if checked {
                StationState::Finished
            } else if i == live && matches!(value, "目前" | "終審中" | "補翻") {
                StationState::Ready
            } else {
                StationState::Inactive
            };
            let motion = f.station_motion(i, state);
            status[i] = value;
            completed[i] = checked;
            preview
                .filter(|_| {
                    f.route_selected == Some(i)
                        && f.inspect.tab == inspect::Tab::Route
                        && self.final_review.is_none()
                        && self.journey != gui_journey::Journey::Workbench
                })
                .unwrap_or(motion)
        });
        let blocked = stopping
            || f.stopped
            || (!active && (f.error.is_some() || review_failed || review_incomplete));
        let mut relay = f.relay.get();
        if blocked || loading {
            relay.flight = None;
        } else if all_passed && relay.station == 5 {
            relay = relay.advance(6);
        } else if checked_copy && !all_passed && relay.station == 6 {
            relay = relay.advance(5);
        }
        f.relay.set(relay);
        let flight = relay.flight.filter(|&(_, to, _, _)| to == live);
        let strip = gui_cat::relay_strip(
            titles,
            motions,
            (!blocked && !saved).then_some(live),
            completed,
            flight,
        )
        .when(inspect_route, |strip| {
            strip.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .children((0..titles.len()).map(|i| {
                        div()
                            .id(("route_station", i))
                            .flex_1()
                            .h_full()
                            .cursor_pointer()
                            .hover(|cell| cell.bg(gpui::rgba(0xad452a10)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.flow.inspect.tab = inspect::Tab::Route;
                                this.flow.route_selected = Some(i);
                                if can_preview {
                                    this.flow.preview_action(Action::Work);
                                }
                                this.show_flow_details = true;
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!("SMOKE_STATION {}", i + 1);
                                }
                                cx.notify();
                            }))
                    })),
            )
        });
        let strip = self.stage_downloads(strip, completed, loading, cx);
        RelayView {
            titles,
            status,
            live,
            strip,
            motions,
            can_preview,
        }
    }

    pub(super) fn final_relay(&self, all_passed: bool, cx: &mut Context<Self>) -> Div {
        let issues = self
            .issue_cache
            .as_ref()
            .filter(|(revision, _)| *revision == self.revision)
            .map_or(0, |(_, ids)| ids.len());
        self.relay_view(6, 0, issues, false, all_passed, cx).strip
    }

    pub(super) fn repair_route(
        &self,
        pending: usize,
        issues: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let view = self.relay_view(3, pending, issues, false, false, cx);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .flex_shrink_0()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("全程路線"),
            )
            .child(view.strip)
            .child(div().flex().children(view.status.map(|label| {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_center()
                    .text_color(rgb(0x6b584e))
                    .child(label)
            })))
    }

    pub(super) fn crew_sidebar(
        &self,
        step: usize,
        pending: usize,
        issues: usize,
        loading: Option<gui_journey::FileLoadingStatus>,
        display: gui_studio::Display,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use inspect::Tab;
        let f = &self.flow;
        let route = flow_text(&self.project.settings.advanced, self.mode);
        let saved = self.current_export().is_some();
        let new_case = self.project.original_baseline.is_some();
        let all_passed = step == 6 && new_case && self.final_ready();
        let stopping = self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed));
        let active = (self.starting || self.cancel.is_some()) && !f.stopped && !stopping;
        let RelayView {
            titles,
            status: labels,
            live,
            strip,
            motions,
            can_preview,
        } = self.relay_view(step, pending, issues, true, false, cx);
        let loaded = !self.project.cues.is_empty();
        let names_enabled = self.project.settings.advanced.review_v9
            || self.project.settings.advanced.v11.quality > 0;
        let names_skipped = names_station_skipped(
            loaded,
            names_enabled,
            step,
            self.project.glossary.scanned,
            self.project.glossary.complete,
        );
        let review_incomplete = self.review_incomplete();
        let review_failed = self.review_system_error();
        let manual = issues > 0 && !all_passed;
        let selected = f.route_selected.unwrap_or(live).min(6);
        let mut d = ROUTE_DETAILS[selected];
        if selected == 2 && self.project.settings.advanced.hybrid_draft {
            d = [
                "原文與設定交給原版程式。",
                "由已安裝或 SUBTRANS_CMD 指定的 llm-subtrans 初翻，使用本機 127.0.0.1:8080 與溫度 0.2。",
                "程式核對結果，失敗時停止，不會自動切回。",
                "初翻完成後再由小隊審校。",
            ];
        } else if selected == 2 && route.smart {
            d[2] = "這輪已有成功譯句時，內容或格式不合的缺句會自動補譯，最多兩次。第二次會告訴模型退回原因。每次都要通過編號、語言和指定用詞檢查。";
            d[3] = "已完成的句子會保留；補譯仍不過就列出幾種譯法，由你挑選、自己填，或略過並沿用綠色譯文；補齊後才開始智慧審校。";
        } else if selected == 3 && route.smart {
            d[3] = "字幕、模型與設定不變時，存檔重開也能保留成功結果並續審未完成部分；變動的內容需要重驗。建議由你決定。";
        } else if selected == 3 && route.review_off {
            d = [
                "目前的翻譯設定。",
                "目前未啟用自動審校。",
                "這一站不會自動選句或比較譯文。",
                "你仍可自行查看譯文；需要審校時可變更設定或手動送審。",
            ];
        } else if selected == 3 && !route.smart {
            d[2] = "按設定選出要審的句子，對照上下文比較原譯和建議。新譯若改掉指定人名或破壞格式，程式會攔下。";
        }
        if loaded && !new_case && (selected == 4 || selected == 5) {
            d = [
                "這是舊工作，沒有新工作的原始基準。",
                "此路線略過新工作的集中終審和技術全檢。",
                "仍可在校對畫面檢查譯文。",
                "確認後可另存字幕副本。",
            ];
        }
        let show_message = !saved
            && !active
            && !stopping
            && !f.stopped
            && (f.error.is_some() || review_failed || review_incomplete || manual);
        let status = if stopping {
            "正在取消，進度會保留"
        } else if let Some(loading) = loading {
            loading.label
        } else if let Some((6, label)) = f.dialog {
            label
        } else if active {
            "正在處理"
        } else if saved {
            "字幕已正式匯出"
        } else if f.stopped {
            "已取消，進度已保留"
        } else if f.error.is_some() || review_failed {
            "系統錯誤"
        } else if review_incomplete {
            "審校未完成，請查看並重試"
        } else if all_passed {
            "可正式匯出 SRT 或 ASS"
        } else if manual {
            "待人工確認"
        } else if new_case && step == 6 {
            self.final_review_status(all_passed)
        } else {
            "等待下一步"
        };
        #[cfg(test)]
        if let Some(loading) = loading {
            assert_eq!(status, loading.label);
            assert_eq!(step, 1);
            assert_eq!(live, 0);
        }
        let mut panel = div()
            .id("crew_sidebar")
            .border_1()
            .border_color(rgb(0xead9c8))
            .w_full()
            .h_full()
            .min_h_0()
            .rounded_2xl()
            .bg(rgb(0xfffdf9))
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(rgb(0x432d26))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div().flex().children(
                            [
                                (Tab::Route, "全程路線"),
                                (Tab::Cues, "逐句對照"),
                                (Tab::Batches, "批次紀錄"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (tab, label))| {
                                div()
                                    .id(("inspect_tab", i))
                                    .px(px(10.))
                                    .border_b_1()
                                    .border_color(rgb(if f.inspect.tab == tab {
                                        0xad452a
                                    } else {
                                        0xfffdf9
                                    }))
                                    .cursor_pointer()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(if f.inspect.tab == tab {
                                        0xad452a
                                    } else {
                                        0x806d62
                                    }))
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.flow.inspect.tab = tab;
                                        this.show_flow_details = true;
                                        #[cfg(test)]
                                        if smoke_endpoint().is_some() {
                                            eprintln!(
                                                "SMOKE_INSPECT {}",
                                                match tab {
                                                    Tab::Route => "Route",
                                                    Tab::Cues => "Cues",
                                                    Tab::Batches => "Batches",
                                                }
                                            );
                                        }
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )
                    .when(show_message || (saved && issues > 0), |row| {
                        row.child(self.flow_message_trigger(cx))
                    })
                    .child(
                        div()
                            .id("crew_flow_collapse")
                            .cursor_pointer()
                            .text_sm()
                            .text_color(rgb(0xad452a))
                            .child(if self.show_flow_details {
                                "收合 ▴"
                            } else {
                                "展開 ▾"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_flow_details = !this.show_flow_details;
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!(
                                        "SMOKE_FLOW_DETAILS {}",
                                        if this.show_flow_details {
                                            "open"
                                        } else {
                                            "closed"
                                        }
                                    );
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(div().text_sm().text_color(rgb(0x806d62)).child(if saved {
                format!("已翻 {} 句　・　字幕已正式匯出", self.project.cues.len())
            } else {
                format!(
                    "已翻 {}　未翻 {}　{}　・{}{}",
                    self.project.cues.len().saturating_sub(pending),
                    pending,
                    if all_passed {
                        "沒有未確認的句子".to_string()
                    } else {
                        format!("工作台待確認 {issues} 句")
                    },
                    status,
                    if new_case && !all_passed && self.final_resume.is_none() {
                        "　・終審另計"
                    } else {
                        ""
                    }
                )
            }))
            .when(show_message && f.message_open, |panel| {
                panel.child(self.flow_message_details(
                    review_failed,
                    review_incomplete,
                    if manual { issues } else { 0 },
                ))
            });
        let next_station = next_relay_station(live, &labels, pending);
        panel = panel.child(strip).child(div().flex().w_full().children(
            labels.into_iter().enumerate().map(|(i, label)| {
                div()
                    .flex_1()
                    .text_center()
                    .text_xs()
                    .text_color(rgb(if i == live { 0xad452a } else { 0x806d62 }))
                    .child(if active && next_station == Some(i) && label == "待處理" {
                        "下一站"
                    } else {
                        label
                    })
            }),
        ));
        if saved {
            let unconfirmed = self.export_unconfirmed();
            panel = panel
                .when(unconfirmed > 0, |panel| {
                    panel.child(
                        div()
                            .rounded_md()
                            .bg(rgb(0xfff3e2))
                            .p_2()
                            .text_sm()
                            .text_color(rgb(0x87481f))
                            .child(format!(
                                "匯出時有 {unconfirmed} 句未確認，已按當時的譯文存檔。可自行選看。"
                            )),
                    )
                })
                .when(f.message_open && issues > 0, |panel| {
                    panel.child(div().text_sm().text_color(rgb(0x806d62)).child(format!(
                        "工作台另有 {issues} 句標記，可到「逐句對照」查看。"
                    )))
                });
        }
        if f.inspect.tab != Tab::Route {
            return if self.show_flow_details {
                panel.child(self.inspector_body(cx))
            } else {
                panel
            };
        }
        let viewing = f.route_selected.is_some();
        let paused = stopping
            || f.stopped
            || (!active
                && (f.error.is_some() || self.job_error || review_failed || review_incomplete));
        let working = active && !self.starting && !viewing && !paused && loading.is_none();
        let (heading, detail, current, next) = if viewing {
            let heading = match motions[selected] {
                Motion::Preview(action, _) => {
                    format!("動作預覽 · {}", gui_cat::ACTIONS[action as usize].1)
                }
                _ => format!("查看第 {} 站", selected + 1),
            };
            (
                heading,
                d[0].to_owned(),
                format!("查看　{}", titles[selected]),
                if saved {
                    "字幕已正式匯出".into()
                } else {
                    format!("實際進度　{}", titles[live])
                },
            )
        } else if let Some(load) = loading {
            (
                load.label.to_owned(),
                "讀取完成後可確認字幕來源".to_owned(),
                titles[live].into(),
                String::new(),
            )
        } else if paused && !saved {
            (
                status.to_owned(),
                format!(
                    "已翻 {} 句，未翻 {pending} 句",
                    self.project.cues.len().saturating_sub(pending)
                ),
                titles[live].into(),
                "保留進度".into(),
            )
        } else {
            let heading = if working && matches!(motions[live], Motion::Live(Action::Wait, _)) {
                "等待模型回覆"
            } else if active {
                display.title
            } else if !loaded {
                "選擇影片、音訊或字幕檔"
            } else if self.journey == gui_journey::Journey::Ready
                && self.project.asr_track.is_some()
            {
                "聽寫完成"
            } else if self.journey == gui_journey::Journey::Ready {
                "準備開始翻譯"
            } else {
                status
            };
            let detail = if working && !display.count.is_empty() {
                display.count
            } else if self.journey == gui_journey::Journey::Ready
                && self.project.asr_track.is_some()
            {
                self.listen_next_step().to_owned()
            } else if loaded {
                format!("共 {} 句　未翻 {pending} 句", self.project.cues.len())
            } else {
                "開檔後，小隊會依序接手工作。".to_owned()
            };
            let next = if !loaded
                || saved
                || self.starting
                || (self.journey == gui_journey::Journey::Ready && self.project.asr_track.is_some())
            {
                String::new()
            } else if live == 6 {
                if self.can_quick_export(pending) {
                    "下一步　一鍵存 SRT".into()
                } else {
                    "下一步　另存字幕".into()
                }
            } else if live == 5 && !all_passed {
                "集中終審可選看".into()
            } else {
                next_station.map_or_else(String::new, |i| format!("下一站　{}", titles[i]))
            };
            (
                heading.to_owned(),
                detail,
                format!("第 {} 站　{}", live + 1, titles[live]),
                next,
            )
        };
        let mut card = Some(gui_cat::progress_card(
            selected,
            motions[selected],
            heading,
            detail,
            if working { display.fraction } else { None },
            current,
            next,
        ));
        if saved && !viewing {
            card = None;
        }
        if !viewing && self.show_flow_details && !saved {
            panel = panel.children(card.take());
        }
        let description =
            div()
                .id("route_description")
                .relative()
                .when(viewing && f.method_tab != methods::Tab::Overview, |v| v.child(div().id("crew-feature").absolute().top(px(8.)).right(px(115.))
                    .child(gui_cat::station_character(selected, px(96.), motions[selected]))))
                .flex_1()
                .min_w_0()
                .min_h_0()
                .rounded_xl()
                .bg(rgb(0xfff8ef))
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .when(viewing, |v| v.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(titles[selected]),
                        )
                        .child(
                            div()
                                .id("route_live")
                                .cursor_pointer()
                                .text_sm()
                                .text_color(rgb(0xad452a))
                                .child("回到目前站")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.flow.route_selected = None;
                                    this.flow.route_preview.1 = None;
                                    this.flow.method_tab = methods::Tab::Overview;
                                    #[cfg(test)]
                                    if smoke_endpoint().is_some() {
                                        eprintln!("SMOKE_STATION live");
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(div().text_xs().text_color(rgb(0x806d62)).child(format!(
                    "實際：{}　／　查看：{}", titles[live], titles[selected]
                ))))
                .child(div().flex().gap_2().children(
                    [(methods::Tab::Overview, "工站說明", "overview"),
                     (methods::Tab::Prompt, "提示詞", "prompt"),
                     (methods::Tab::Rules, "固定檢查", "rules")]
                        .into_iter().map(|(tab, label, event)| {
                            div().id(event).cursor_pointer().px_2().py_1()
                                .rounded_md().text_sm()
                                .bg(rgb(if f.method_tab == tab { 0xad452a } else { 0xf3e4d4 }))
                                .text_color(rgb(if f.method_tab == tab { 0xffffff } else { 0x59443a }))
                                .child(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.flow.method_tab = tab;
                                    #[cfg(test)]
                                    if smoke_endpoint().is_some() { eprintln!("SMOKE_METHOD {event}"); }
                                    cx.notify();
                                }))
                        })
                ))
                .child(div().id("method_content").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap_2()
                .when(can_preview && f.route_selected.is_some(), |v| v.child(
                    div().flex().flex_wrap().items_center().gap_1().text_xs()
                        .child("預覽動作")
                        .children(gui_cat::ACTIONS.into_iter().map(|(action, label)| {
                            div().id(("preview_action", action as usize))
                                .cursor_pointer().px_1().py_1().rounded_md()
                                .bg(rgb(if f.route_preview.1.is_some_and(|(a, _)| a == action) {
                                    0xffd6bc
                                } else { 0xf3e4d4 }))
                                .hover(|style| style.bg(rgb(0xffddc7)))
                                .child(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.flow.preview_action(action);
                                    cx.notify();
                                }))
                        }))
                ))
                .when(f.method_tab == methods::Tab::Overview, |v| v
                .children(card)
                .when(selected >= 2, |v| {
                    let tip = match selected {
                        _ if labels[selected] == "略過" => "這次略過這一站，沒有這一站的字幕可下載。",
                        2 => "初譯完成後，點橘貓右上角的箭頭，再按「下載 SRT」。下載不會中斷審校。",
                        6 => "正式匯出 SRT 後，可點螢火蟲右上角的箭頭再存一份。匯出 ASS 不會產生 SRT。",
                        _ => "角色右上角有箭頭時，點它可下載這一站完成時的 SRT。想保留這一版，請在換檔前下載。",
                    };
                    v.child(div().text_sm().text_color(rgb(0x126250)).child(tip))
                })
                .when(selected == 2, |v| {
                    v.child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xad452a))
                            .child(route.translation_detail),
                    ).child(div().text_sm().child(VOICE_RULE))
                })
                .when(selected == 3, |v| {
                    v.child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xad452a))
                            .child(route.review_detail),
                    )
                })
                .when(
                    selected == 2 && f.translating.is_some() && f.batch > 0,
                    |v| {
                        v.child(div().text_sm().text_color(rgb(0xad452a)).child(format!(
                            "{} · 本批 {} 句",
                            f.translating.unwrap_or_default(),
                            f.batch
                        )))
                    },
                )
                .when(selected == 3 && f.total > 0, |v| {
                    v.child(div().text_sm().text_color(rgb(0xad452a)).child(format!(
                        "{} · 已處理 {}/{} 組",
                        f.review_label, f.done, f.total
                    )))
                })
                .when(selected == 3 && route.smart && f.smart.total > 0, |v| {
                    v.children(
                        [
                            ("保留原譯", f.smart.low_done, f.smart.low),
                            ("一起修正", f.smart.medium_done, f.smart.medium),
                            ("仔細核對", f.smart.high_done, f.smart.high),
                        ]
                        .into_iter()
                        .map(|(name, done, total)| {
                            div().text_sm().child(format!(
                                "{}：{}",
                                name,
                                branch_status(true, done, total)
                            ))
                        }),
                    )
                })
                .children(
                    ["資料", "作法", "怎麼檢查", "結果與下一步"]
                        .into_iter()
                        .zip(d)
                        .map(|(title, body)| {
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child(title),
                                )
                                .child(div().text_sm().child(body))
                        }),
                ))
                .when(f.method_tab == methods::Tab::Prompt, |v| {
                    let skipped = loaded && !new_case && (selected == 4 || selected == 5);
                    let templates = if skipped || (selected == 1 && names_skipped) || (selected == 3 && route.review_off) {
                        Vec::new()
                    } else {
                        subtitle_crew::prompt_guide::templates(selected, &self.project.settings.advanced, self.mode)
                    };
                    let no_model = skipped || (selected == 1 && names_skipped) || (selected == 3 && route.review_off) || templates.is_empty();
                    let hybrid_excerpt = (selected == 2 && self.project.settings.advanced.hybrid_draft)
                        .then(subtitle_crew::hybrid::instruction_excerpt).flatten();
                    #[cfg(test)]
                    if std::env::var_os("SUBTRANS_HYBRID_SMOKE").is_some() && selected == 2 {
                        eprintln!("SMOKE_HYBRID_PROMPT {} builtin={}", hybrid_excerpt.as_deref().unwrap_or("missing").replace('\n', " "), !templates.is_empty());
                    }
                    v.child(div().text_sm().child(methods::prompt_intro(selected, skipped, names_skipped, route.review_off, route.smart, self.project.settings.advanced.hybrid_draft)))
                        .when(selected == 2 && self.project.settings.advanced.hybrid_draft, |v| {
                            v.child(div().text_sm().font_weight(gpui::FontWeight::BOLD).child("目前原版程式的指示檔節錄（非完整提示詞）"))
                                .child(div().text_sm().child(hybrid_excerpt.unwrap_or_else(|| "找不到可核對的原版指示檔，無法顯示節錄。".into())))
                        })
                        .when(!no_model, |v| v.child(div().text_sm().font_weight(gpui::FontWeight::BOLD).child("引擎指令節錄"))
                            .child(div().text_xs().child("【】代表代入資料，未帶入本片內容，非本批送出紀錄；模型回答可能不同。")))
                        .when(selected == 5 && !skipped, |v| v.child(div().text_sm().child("「優先抽查」使用本機模型時，進終審就在背景送出沒標疑點的句子；使用線上模型時，要按「開始抽查」才送。評讀若選擇匯入，不會發送評讀請求；字卡補譯預設關閉。"))
                            .child(div().text_sm().font_weight(gpui::FontWeight::BOLD).child("字卡補譯（預設關閉）"))
                            .child(div().text_sm().child(methods::SCREEN_CARD_PROMPT)))
                        .children(templates.into_iter().map(|(title, body)| div().flex().flex_col().gap_1()
                            .child(div().text_sm().font_weight(gpui::FontWeight::BOLD).child(title))
                            .child(div().text_sm().child(body))))
                })
                .when(f.method_tab == methods::Tab::Rules, |v| {
                    v.child(div().text_sm().font_weight(gpui::FontWeight::BOLD).child("確定性檢查（deterministic）"))
                        .child(div().text_sm().child("相同輸入、設定和程式版本會得到相同檢查結果；模型輸出並非固定。規則只標出可辨識問題，仍需人工判斷。"))
                        .when(selected == 2, |v| v.child(div().text_sm().child(VOICE_RULE)))
                        .child(div().text_sm().child(methods::rules(selected, loaded && !new_case, names_skipped, route.review_off, route.smart, self.project.settings.advanced.hybrid_draft)))
                        .when(selected == 4 && !(loaded && !new_case), |v| v.child(div().text_sm().child(subtitle_crew::final_review::reading_rules_text())))
                })
                );
        panel = panel.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap_3()
                .when(self.show_flow_details, |row| row.child(description)),
        );
        panel
    }

    pub(super) fn flow_strip(
        &self,
        pending: usize,
        issues: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let f = &self.flow;
        let p = &self.project;
        let route = flow_text(&p.settings.advanced, self.mode);
        let n = p.cues.len();
        let names = p.settings.advanced.review_v9 || p.settings.advanced.v11.quality > 0;
        let scan = p.glossary.scanned.max(f.scan).min(n);
        let needs_scan = names && !p.glossary.complete && pending > 0;
        let saved = self.current_export().is_some();
        let all_passed = p.original_baseline.is_some() && pending == 0 && self.final_ready();
        let final_step = final_step_text(p.original_baseline.is_some(), saved, all_passed);
        let active = self.cancel.is_some() || self.starting;
        let repair_ready = !active
            && f.dialog.is_none()
            && f.error.is_none()
            && self.journey == gui_journey::Journey::Workbench
            && self.repair_ready();
        let stopping = self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed));
        let reviewing = f.reviewing && active;
        let smart_running = active && route.smart && f.smart.total > 0 && f.last_station == Some(3);
        let review_incomplete = self.review_incomplete();
        let review_failed = !active && !f.stopped && self.review_system_error();
        let state = self.workflow_state(pending, issues);
        let current = if let Some((station, _)) = f.dialog {
            station
        } else if stopping || f.stopped {
            f.last_station.unwrap_or(0)
        } else if !active && needs_scan && state == crate::gui_studio::WorkflowState::Ready {
            1
        } else {
            state.station(pending)
        };
        let (step, mut hint) = if let Some((i, label)) = f.dialog {
            (i, label.to_owned())
        } else if stopping {
            (current, "正在取消，已完成的部分會保留".into())
        } else if smart_running {
            (
                3,
                format!("找問題 · 已處理 {}/{} 句", f.smart.completed, f.smart.total),
            )
        } else if reviewing {
            (
                3,
                format!(
                    "{} · 本次已處理 {} 組 → {}",
                    f.review_label,
                    f.done,
                    if pending > 0 && f.translating.is_some() {
                        "下一批翻譯"
                    } else {
                        "確認建議"
                    }
                ),
            )
        } else if self.starting {
            (current, "準備連線…".into())
        } else if active && f.translating.is_none() {
            (1, "掃描全片  →  繼續翻譯".into())
        } else if let Some(label) = f.translating.filter(|_| active) {
            let mut msg = label.to_string();
            if f.batch > 0 {
                msg.push_str(&format!(" · 已處理 {}/{} 句", f.progress, f.batch));
            }
            if f.retries > 0 {
                msg.push_str(&format!(" · 重試 {} 次", f.retries));
            }
            (2, msg)
        } else if f.stopped {
            (
                current,
                if needs_scan {
                    "已取消，進度已保留 → 按「整理名詞再翻譯」繼續"
                } else if pending > 0 {
                    "已取消，進度已保留 → 繼續補翻未完成的句子"
                } else {
                    "已取消，保留已完成的進度"
                }
                .into(),
            )
        } else if p.settings.advanced.review_v9
            && needs_scan
            && (pending == n || p.original_baseline.is_none())
        {
            (1, "按「整理名詞再翻譯」開始".into())
        } else if state == crate::gui_studio::WorkflowState::Ready && pending > 0 {
            (2, format!("共 {pending} 句  →  開始翻譯"))
        } else if pending > 0 {
            (2, format!("還有 {pending} 句  →  繼續補翻"))
        } else if saved {
            (5, "點角色右上角的箭頭，可以另存該站的字幕。".into())
        } else if self.can_quick_export(pending) {
            (
                5,
                format!(
                    "一鍵存 SRT 到{}，也可查看終審",
                    self.quick_export_location()
                ),
            )
        } else if all_passed {
            (5, format!("下一步  →  {}", final_step.2))
        } else if issues > 0 {
            (
                4,
                if p.original_baseline.is_some() {
                    format!("檢查 {issues} 句  →  集中終審")
                } else {
                    format!("檢查 {issues} 句  →  存成字幕")
                },
            )
        } else {
            (5, format!("下一步  →  {}", final_step.2))
        };
        if !active
            && !self.no_file
            && pending == 0
            && p.settings.advanced.v11.quality > 0
            && !p.v11.complete
            && f.error.is_none()
        {
            hint = "改善尚未完成，按「翻成繁中」繼續".into();
        }
        if !active && f.dialog.is_none() && f.error.as_ref() == Some(&self.status) {
            hint = if pending > 0 {
                "已保留進度；請看下方原因，可重試或手動修改未翻句"
            } else {
                "工作未完成，請看下方原因"
            }
            .into();
        }
        if !saved
            && !active
            && f.dialog.is_none()
            && f.error.is_none()
            && review_incomplete
            && pending == 0
        {
            hint = "審校未完成，按「AI 檢查」或「返回引導」重新審校".into();
        }
        if repair_ready {
            hint = "字幕已補齊  →  繼續審校".into();
        } else if self.no_file {
            hint = "開始後，燈號會跟著進度亮起".into();
        }
        let saved_review = saved_review_status(
            active,
            review_incomplete,
            f.stopped,
            f.error.is_some(),
            f.total > 0 || f.smart.total > 0,
            &p.review_session.units,
        );
        let v11 = route.smart;
        let loaded = !self.no_file && n > 0;
        let translated = loaded && pending == 0;
        let review_done = translated
            && !route.review_off
            && !active
            && !f.stopped
            && f.error.is_none()
            && !reviewing
            && !review_incomplete
            && (if v11 {
                f.smart.total > 0
                    && f.smart.completed + f.smart.failed >= f.smart.total
                    && f.smart.failed == 0
            } else {
                f.total > 0 && f.done >= f.total && f.failed == 0
            });
        let relay_step = if !loaded {
            0
        } else if repair_ready {
            3
        } else if active || stopping || f.stopped {
            f.last_station.map_or(1, |s| s + 1)
        } else if !translated {
            if pending == n {
                1
            } else {
                3
            }
        } else if review_incomplete || review_failed {
            4
        } else {
            6
        };
        let relay = self.relay_view(relay_step, pending, issues, false, all_passed, cx);
        let mut values = relay.status.map(str::to_owned);
        if loaded {
            values[0] = format!("{n} 句");
            if names && relay.status[1] != "略過" {
                values[1] = format!("{scan}/{n} 句");
            }
            values[2] = format!("{}/{} 句", n.saturating_sub(pending), n);
            values[3] = workbench_review_value(
                reviewing || smart_running,
                review_failed,
                review_incomplete,
                review_done && issues > 0 && !all_passed,
                if v11 && f.smart.total > 0 {
                    format!("{}/{} 句", f.smart.completed, f.smart.total)
                } else if !v11 && f.total > 0 {
                    format!("{}/{} 組", f.done, f.total)
                } else {
                    saved_review.unwrap_or(relay.status[3]).into()
                },
            );
        }
        if saved && values[3] == "待人工確認" {
            values[3] = "可選看".into();
        }
        let branches = [
            ("保留原譯", f.smart.low_done, f.smart.low),
            ("一起修正", f.smart.medium_done, f.smart.medium),
            ("仔細核對", f.smart.high_done, f.smart.high),
        ];
        let running = active || f.dialog.is_some();
        let show_message = !running
            && !f.stopped
            && (f.error.is_some()
                || review_failed
                || review_incomplete
                || (issues > 0 && !all_passed));
        div()
            .w_full()
            .flex_shrink_0()
            .my_2()
            .px_4()
            .py_3()
            .rounded_lg()
            .bg(rgb(0xfffdf9))
            .flex()
            .flex_col()
            .gap_3()
            .text_color(rgb(0x432d26))
            .when(saved, |p| p.children(self.completion_banner(false, cx)))
            .when(!saved || f.export_details, |panel| panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .when(self.export_changed(), |r| r.children(self.completion_banner(false, cx)))
                    .when(!self.export_changed(), |r| r.child(div()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(0x432d26))
                            .child("即時流程")))
                    .child(div().text_sm().child(if state == crate::gui_studio::WorkflowState::Cancelling { format!("● {}", state.status()) } else if repair_ready { "● 字幕已補齊".into() } else if !running && !f.stopped && (f.error.is_some() || review_failed) { "● 系統錯誤".into() } else if !running && !f.stopped && !saved && !all_passed && state == crate::gui_studio::WorkflowState::NeedsDecision { "● 待人工確認".into() } else if running || saved || review_done { flow_status(f, running, saved, review_done, review_incomplete).to_string() } else { format!("● {}", state.status()) }))
                    .when(show_message, |row| row.child(self.flow_message_trigger(cx)))
                    .child(div().flex_1())
                    .when(
                        self.journey == crate::gui_journey::Journey::Workbench
                            && !running && self.can_find_film(),
                        |row| row.child(self.film_button("film", cx)),
                    )
                    .when(v11, |row| row.children(branches.into_iter().enumerate().map(|(index, (label, done, count))| {
                        let seen = f.smart.total > 0;
                        let color = if seen && count > 0 {
                            if done == count { 0x13826f } else { 0xad452a }
                        } else { 0x806d62 };
                        div().id(("flow_branch", index)).cursor_pointer()
                            .text_xs().text_color(rgb(color))
                            .child(format!("{label} {}", branch_status(seen, done, count)))
                            .on_click(cx.listener(move |studio, _, _, cx| {
                                studio.flow.selected = Some(7 + index);
                                cx.notify();
                            }))
                    })))
                    .child(
                        div()
                            .id("flow_history")
                            .cursor_pointer()
                            .text_sm()
                            .child(if f.expanded {
                                "收起紀錄 ▴"
                            } else {
                                "交接紀錄 ▾"
                            })
                            .on_click(cx.listener(|studio, _, _, cx| {
                                studio.flow.expanded = !studio.flow.expanded;
                                cx.notify();
                            })),
                    ),
            ))
            .child(div().flex().flex_col().child(relay.strip)
                .child(div().flex().w_full().children(values.into_iter().enumerate().map(|(i, value)| {
                    div().id(("flow_node", i)).cursor_pointer().flex_1().text_center()
                        .text_xs().line_height(px(22.))
                        .text_color(rgb(if running && step == i { 0xad452a } else { 0x806d62 }))
                        .child(value)
                        .on_click(cx.listener(move |studio, _, _, cx| {
                            studio.flow.selected = Some(i);
                            cx.notify();
                        }))
                }))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .child(div().flex_1().min_w_0().child(if let Some(i) = f.selected.filter(|i| *i >= 7) {
                        let (label, done, count) = branches[i - 7];
                        if f.smart.total == 0 {
                            format!("{label} · 等待資料 · 並行上限 {}", p.settings.advanced.smart_concurrency)
                        } else {
                            format!(
                                "{label} · {} · 全片沿用 {} 句、失敗 {} 句、建議 {} 項 · 並行上限 {}",
                                branch_status(true, done, count), f.smart.cached, f.smart.failed, f.smart.proposed, p.settings.advanced.smart_concurrency
                            )
                        }
                    } else if let Some(i) = f.selected {
                        format!(
                            "{} · {}{}",
                            match i { 2 => route.translation, 3 => route.review, _ => relay.titles[i] },
                            hint,
                            match i {
                                2 => format!(" · {} · 翻譯前後精簡連續長音", route.translation_detail),
                                3 => format!(" · {}", route.review_detail),
                                _ => String::new(),
                            }
                        )
                    } else {
                        hint
                    }))
                    .children(self.translation_time.timer(state, false)),
            )
            .when(show_message && f.message_open && (!saved || f.export_details), |panel| {
                panel.child(self.flow_message_details(review_failed, review_incomplete, if all_passed { 0 } else { issues }))
            })
            .when(f.expanded && (!saved || f.export_details), |view| {
                view.child(
                    div()
                        .id("flow_log")
                        .max_h(px(96.))
                        .overflow_y_scroll()
                        .text_sm()
                        .when(f.history.is_empty(), |list| {
                            list.child("工作開始後會在這裡顯示最新紀錄")
                        })
                        .children(f.history.iter().map(|item| div().child(item.message.clone()))),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_text_tracks_settings_and_events() {
        use subtitle_crew::model::{AdvancedSettings, Mode};
        let mut settings = AdvancedSettings {
            review_v10: true,
            ..Default::default()
        };
        let standard = flow_text(&settings, Mode::Standard);
        assert_eq!(standard.translation, "初譯與比對");
        assert_eq!(standard.review, "略過審校");
        assert_eq!(flow_text(&settings, Mode::Quick).translation, "初譯");
        assert!(standard.review_off);
        assert!(flow_text(&settings, Mode::Risk)
            .review_detail
            .contains("有風險"));
        assert!(flow_text(&settings, Mode::Smart)
            .review_detail
            .contains("並抽樣"));
        assert!(!flow_text(&settings, Mode::Full).review_off);
        settings.review_v11 = true;
        assert_eq!(flow_text(&settings, Mode::Standard).review, "智慧審校");
        let smart = flow_text(&settings, Mode::Smart);
        assert_eq!(smart.translation, "初譯");
        assert_eq!(smart.review, "智慧審校");
        settings.hybrid_draft = true;
        assert_eq!(flow_text(&settings, Mode::Smart).translation, "混合初翻");
        assert_eq!(flow_text(&settings, Mode::Smart).review, "智慧審校");
        settings.hybrid_draft = false;
        settings.review_v10 = false;
        settings.review_v11 = false;
        assert_eq!(flow_text(&settings, Mode::Full).translation, "翻譯");
        let mut flow = Flow::default();
        flow.update("校訂草稿", 0, 3, false);
        assert!(flow.history.front().unwrap().message.contains("校訂草稿"));
        flow.update("比較兩份譯文", 0, 3, false);
        assert!(flow
            .history
            .front()
            .unwrap()
            .message
            .contains("比較兩份譯文"));
        flow.update("重試", 0, 3, false);
        assert_eq!(flow.retries, 1);
    }

    #[test]
    fn final_review_and_unassigned_branches_are_explicit() {
        assert_eq!(final_step_text(true, false, false).0, "終審與匯出");
        assert!(final_step_text(true, false, false)
            .2
            .contains("可查看有疑點的句子"));
        assert!(ROUTE_DETAILS[5][1].contains("沒有疑點的句子不用按"));
        assert!(ROUTE_DETAILS[5][1].contains("綠色是現在會匯出的譯文"));
        assert!(ROUTE_DETAILS[5][3].contains("註明句數"));
        assert!(ROUTE_DETAILS[5][3].contains("沒有疑點不代表一定正確"));
        assert!(ROUTE_DETAILS[5][3].contains("隨時可以正式匯出"));
        assert_eq!(
            final_step_text(true, false, true),
            ("匯出副本", "SRT 或 ASS", "正式匯出 SRT 或 ASS")
        );
        assert_eq!(final_step_text(true, true, true).0, "儲存");
        assert_eq!(final_step_text(false, false, false).2, "儲存字幕");
        assert_eq!(branch_status(true, 0, 0), "未派工");
        assert_eq!(branch_status(false, 0, 0), "等待");
        assert_eq!(branch_status(true, 1, 2), "1/2");
    }

    #[test]
    fn flow_status_does_not_hide_review_failure() {
        let mut flow = Flow {
            failed: 1,
            ..Default::default()
        };
        assert_eq!(flow_status(&flow, false, true, false, true), "● 審校未完成");
        assert_eq!(flow_status(&flow, true, true, false, true), "● 進行中");
        assert_eq!(
            workbench_review_value(false, false, true, false, "等待".into()),
            "未完成"
        );
        assert_eq!(
            workbench_review_value(false, true, true, true, "等待".into()),
            "系統錯誤"
        );
        assert_eq!(
            workbench_review_value(false, false, false, true, "等待".into()),
            "待人工確認"
        );
        assert_eq!(
            workbench_review_value(true, true, true, true, "1/2 組".into()),
            "1/2 組"
        );
        assert_eq!(
            workbench_review_value(false, false, false, false, "等待".into()),
            "等待"
        );
        flow.failed = 0;
        assert_eq!(flow_status(&flow, false, true, false, false), "● 已存檔");
        assert_eq!(flow_status(&flow, false, false, false, false), "● 尚未開始");
        flow.smart.failed = 1;
        assert_eq!(
            flow_status(&flow, false, false, false, true),
            "● 審校未完成"
        );
    }

    #[test]
    fn handoff_counts_only_processed_groups() {
        let mut f = Flow::default();
        let progress = subtitle_crew::smart::Progress {
            total: 5,
            completed: 3,
            low: 1,
            medium: 1,
            high: 1,
            failed: 1,
            proposed: 1,
            cached: 1,
            ..Default::default()
        };
        f.smart_progress(&subtitle_crew::smart::Progress::default());
        assert!(f.history.is_empty());
        f.smart_progress(&progress);
        assert_eq!(
            f.history[0].message,
            "智慧審校 · 已處理 3/5 句，提出 1 項建議，失敗 1 句"
        );
        assert_eq!(f.history[0].kind, HistoryKind::Other);
        assert_eq!(
            (
                f.smart.total,
                f.smart.completed,
                f.smart.failed,
                f.smart.cached
            ),
            (5, 3, 1, 1)
        );
        f.review("準備審校", 0, 0);
        assert_eq!(f.history[0].message, "準備審校");
        f.update("初譯", 0, 10, false);
        f.update("審校", 0, 3, true);
        assert_eq!(f.history[0].kind, HistoryKind::Model);
        f.update("核對原意", 0, 3, true);
        assert_eq!(f.history[0].kind, HistoryKind::Model);
        f.update("核對", 0, 3, true);
        f.update("審校", 3, 3, true);
        f.update("拆批重試", 0, 0, false);
        assert!(!f.reviewing);
        f.update("審校", 1, 2, true);
        assert_eq!((f.done, f.total, f.retries), (4, 5, 1));
        f.finish_review(true, 1);
        assert!(f.stopped && !f.reviewing);
        for i in 0..100 {
            f.log(i.to_string());
        }
        f.log("99");
        assert_eq!(f.history.len(), 80);
        f.update("正在初譯", 0, 3, false);
        assert_eq!(f.history[0].kind, HistoryKind::Model);
        f.update("檢查譯文", 0, 3, false);
        assert_eq!(f.history[0].kind, HistoryKind::Rule);
        f.update("未知動作", 0, 3, false);
        assert_eq!(f.history[0].kind, HistoryKind::Other);
        f.review_restart_needed = true;
        f.begin();
        assert!(f.review_restart_needed);
        assert_eq!(f.history.len(), 80);
        assert_eq!(f.history[3].message, "99");
        assert!(!f.stopped && f.total == 0);
    }
}
