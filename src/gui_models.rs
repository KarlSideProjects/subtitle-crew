use super::*;
use gpui::FontWeight;
use std::{path::Path, sync::atomic::AtomicU8, time::Instant};

const PAUSE: u8 = 1;
const CANCEL: u8 = 2;
const ACTION_ERROR: &str = "無法讀取或清理模型資料夾，請檢查磁碟與資料夾權限";
const DOWNLOAD_ERROR: &str = "下載或校驗失敗。請檢查網路及磁碟空間，再試一次。";

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Inventory,
    Download,
    RemoveParts,
    RemoveModel,
    Probe,
}

#[derive(Clone, Copy, serde::Deserialize)]
struct Inventory {
    done: u64,
    total: u64,
    ready: u64,
    partial: u64,
    complete: bool,
    free: u64,
}

#[derive(Clone, Copy, Default, serde::Deserialize)]
struct Download {
    done: u64,
    total: u64,
    received: u64,
    #[serde(default)]
    validating: bool,
    storage: Option<Inventory>,
}

struct Job {
    action: Action,
    stop: Arc<AtomicBool>,
    intent: Arc<AtomicU8>,
    transfer: Download,
    estimate: String,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) visible: bool,
    inventory: Option<Inventory>,
    job: Option<Job>,
    confirm: Option<Action>,
    notice: String,
    devices: Option<[&'static str; 3]>,
}

impl State {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }
}

struct Outcome {
    inventory: Result<Inventory, String>,
    notice: String,
    devices: Option<[&'static str; 3]>,
}

fn read_result<T: serde::de::DeserializeOwned>(work: &Path) -> Result<T, String> {
    std::fs::read(work.join("model-result.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| ACTION_ERROR.to_owned())
}

fn run_action(work: &Path, action: &str, stop: &AtomicBool) -> Result<Inventory, String> {
    asr::run(
        &mut asr::recognizer(work, action, "")?,
        stop,
        ACTION_ERROR,
        || {},
    )?;
    read_result(work)
}

fn test_device(work: &Path, stop: &AtomicBool, action: &str) -> &'static str {
    if stop.load(Ordering::Relaxed) {
        return "尚未測試";
    }
    let _ = std::fs::remove_file(work.join("model-result.json"));
    let tested = asr::recognizer(work, action, "").and_then(|mut cmd| {
        asr::run(&mut cmd, stop, "無法執行運算測試", || {})?;
        read_result::<String>(work)
    });
    match tested.as_deref() {
        Ok("passed") => "運算測試通過",
        Ok("unavailable") => "目前環境無法使用",
        _ => "運算測試失敗",
    }
}

fn work(
    action: Action,
    stop: &AtomicBool,
    intent: &AtomicU8,
    tx: std::sync::mpsc::Sender<Download>,
) -> Result<Outcome, String> {
    let cache = asr::cache_dir()?;
    let _lock = asr::lock_cache(&cache)?;
    let work = tempfile::tempdir_in(&cache).map_err(|_| asr::SPACE)?;
    let work = work.path();
    let mut notice = String::new();
    let mut devices = None;
    let inventory = match action {
        Action::Inventory => run_action(work, "inventory", stop),
        Action::RemoveParts => {
            notice = "已清除未完成的下載。".into();
            run_action(work, "clean-parts", stop)
        }
        Action::RemoveModel => {
            notice = "已移除本機模型和下載暫存。".into();
            run_action(work, "clean-model", stop)
        }
        Action::Probe => {
            let nvidia = test_device(work, stop, "probe-cuda");
            #[cfg(windows)]
            let amd = if std::env::current_exe()
                .ok()
                .and_then(|path| path.parent().map(|root| root.join("amd/ready")))
                .is_some_and(|marker| marker.is_file())
            {
                test_device(work, stop, "probe-rocm")
            } else {
                "尚未安裝 AMD 運算套件"
            };
            #[cfg(not(windows))]
            let amd = test_device(work, stop, "probe-rocm");
            let cpu = test_device(work, stop, "probe-cpu");
            if stop.load(Ordering::Relaxed) {
                notice = "已停止運算測試。".into();
            } else {
                devices = Some([nvidia, amd, cpu]);
            }
            run_action(work, "inventory", &AtomicBool::new(false))
        }
        Action::Download => {
            let mut last = None;
            let path = work.join("asr-live.json");
            let result = asr::run(
                &mut asr::recognizer(work, "download-model", "")?,
                stop,
                DOWNLOAD_ERROR,
                || {
                    let update = std::fs::read(&path)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<Download>(&bytes).ok());
                    if let Some(data) = update.filter(|data| {
                        data.done <= data.total
                            && last != Some((data.done, data.received, data.validating))
                    }) {
                        last = Some((data.done, data.received, data.validating));
                        let _ = tx.send(data);
                    }
                },
            );
            let refresh = AtomicBool::new(false);
            match intent.load(Ordering::Relaxed) {
                CANCEL => {
                    notice = "已取消下載並清除未完成的檔案。".into();
                    run_action(work, "clean-parts", &refresh)
                }
                PAUSE if result.as_ref().err().map(String::as_str) == Some(asr::CANCELLED) => {
                    notice = "已暫停。下次可從保留的資料續傳。".into();
                    run_action(work, "inventory", &refresh)
                }
                _ => {
                    notice = result
                        .err()
                        .unwrap_or_else(|| "模型已下載並通過完整性校驗。".into());
                    run_action(work, "inventory", &refresh)
                }
            }
        }
    };
    Ok(Outcome {
        inventory,
        notice,
        devices,
    })
}

fn size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{:.1} KB", bytes as f64 / 1_000.0)
    } else {
        format!("{bytes} B")
    }
}

fn button(
    id: &'static str,
    label: &'static str,
    cx: &mut Context<Studio>,
    act: impl Fn(&mut Studio, &mut Context<Studio>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(0xd8bba4))
        .bg(rgb(0xfffdf9))
        .text_color(rgb(0x8a3522))
        .cursor_pointer()
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
}

impl Studio {
    pub(super) fn open_models(&mut self, cx: &mut Context<Self>) {
        self.models.visible = true;
        if self.models.busy() {
            cx.notify();
        } else {
            self.start_model_action(Action::Inventory, cx);
        }
    }

    fn start_model_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.models.busy() {
            return;
        }
        self.models.confirm = None;
        self.models.notice.clear();
        let stop = Arc::new(AtomicBool::new(false));
        let intent = Arc::new(AtomicU8::new(0));
        self.models.job = Some(Job {
            action,
            stop: stop.clone(),
            intent: intent.clone(),
            transfer: Download::default(),
            estimate: String::new(),
        });
        cx.notify();
        let (tx, rx) = std::sync::mpsc::channel();
        let task = cx
            .background_executor()
            .spawn(async move { work(action, &stop, &intent, tx) });
        cx.spawn(async move |this, cx| {
            if action == Action::Download {
                let mut rate = crate::update_rate::Rate::default();
                let started = Instant::now();
                let mut data = Download::default();
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    match rx.try_recv() {
                        Ok(first) => data = rx.try_iter().last().unwrap_or(first),
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                        Err(_) => {}
                    }
                    if this
                        .update(cx, |this, cx| {
                            if let Some(job) = &mut this.models.job {
                                job.transfer = data;
                                if data.total > 0 {
                                    let total_network = data.received + (data.total - data.done);
                                    job.estimate =
                                        rate.tick(started.elapsed(), data.received, total_network);
                                }
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            }
            let outcome = task.await;
            let _ = this.update(cx, |this, cx| {
                this.models.job = None;
                match outcome {
                    Ok(result) => {
                        this.models.notice = result.notice;
                        if let Some(devices) = result.devices {
                            this.models.devices = Some(devices);
                        }
                        match result.inventory {
                            Ok(inventory) => this.models.inventory = Some(inventory),
                            Err(error) => {
                                this.models.inventory = None;
                                this.models.notice = error;
                            }
                        }
                    }
                    Err(error) => {
                        this.models.inventory = None;
                        this.models.notice = error;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_model_download(&mut self, intent: u8, cx: &mut Context<Self>) {
        if let Some(job) = self
            .models
            .job
            .as_ref()
            .filter(|job| job.action == Action::Download)
        {
            job.intent.store(intent, Ordering::Relaxed);
            job.stop.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    pub(super) fn model_page(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.models;
        let download = state
            .job
            .as_ref()
            .filter(|job| job.action == Action::Download);
        let storage = download
            .and_then(|job| job.transfer.storage)
            .or(state.inventory);
        let capacity = storage.map_or_else(
            || "磁碟剩餘空間待確認".into(),
            |data| {
                format!(
                    "磁碟剩餘 {}　·　已存模型 {}　·　下載暫存 {}",
                    size(data.free),
                    size(data.ready),
                    size(data.partial)
                )
            },
        );
        let transfer = download
            .map(|job| (job.transfer.done, job.transfer.total))
            .filter(|(_, total)| *total > 0)
            .or_else(|| state.inventory.map(|data| (data.done, data.total)));
        let progress = transfer.map_or_else(
            || "完整模型約 4.30 GB".into(),
            |(done, total)| format!("模型檔案 {} / {}", size(done), size(total)),
        );
        let status = match download {
            Some(job) if job.intent.load(Ordering::Relaxed) == PAUSE => "正在暫停…".into(),
            Some(job) if job.intent.load(Ordering::Relaxed) == CANCEL => {
                "正在取消並清理暫存…".into()
            }
            Some(job) if job.transfer.total == 0 => "正在連線或校驗本機資料…".into(),
            Some(job) if job.transfer.validating || job.transfer.done == job.transfer.total => {
                "正在校驗下載的檔案…".into()
            }
            Some(job) => job.estimate.clone(),
            None if state.busy() => match state.job.as_ref().map(|job| job.action) {
                Some(Action::Probe) => "正在執行裝置運算測試…".into(),
                Some(Action::RemoveModel | Action::RemoveParts) => "正在清理模型資料夾…".into(),
                _ => "正在讀取模型資料夾…".into(),
            },
            None if !state.notice.is_empty() => state.notice.clone(),
            None if state.inventory.is_some_and(|data| data.complete) => {
                "模型檔案齊全，使用前會再校驗。".into()
            }
            None if state.inventory.is_some_and(|data| data.partial > 0) => {
                "有未完成的下載，可以續傳。".into()
            }
            None => "可先下載模型，供影片的本機語音辨識使用。".into(),
        };
        let mut controls = div().flex().flex_wrap().gap_2();
        if let Some(job) = download {
            if job.intent.load(Ordering::Relaxed) == 0 {
                controls = controls
                    .child(button("models_pause", "暫停", cx, |this, cx| {
                        this.stop_model_download(PAUSE, cx)
                    }))
                    .child(button(
                        "models_cancel",
                        "取消並清除暫存",
                        cx,
                        |this, cx| this.stop_model_download(CANCEL, cx),
                    ));
            }
        } else if state
            .job
            .as_ref()
            .is_some_and(|job| job.action == Action::Probe)
        {
            controls = controls.child(button(
                "models_stop_probe",
                "停止運算測試",
                cx,
                |this, cx| {
                    if let Some(job) = &this.models.job {
                        job.stop.store(true, Ordering::Relaxed);
                        cx.notify();
                    }
                },
            ));
        } else if !state.busy() && state.confirm.is_none() {
            if let Some(data) = state.inventory {
                if !data.complete {
                    let label = if data.partial > 0 {
                        "繼續下載"
                    } else {
                        "下載模型"
                    };
                    controls = controls.child(button("models_download", label, cx, |this, cx| {
                        this.start_model_action(Action::Download, cx)
                    }));
                } else {
                    controls =
                        controls.child(button("models_verify", "校驗模型", cx, |this, cx| {
                            this.start_model_action(Action::Download, cx)
                        }));
                }
                if data.partial > 0 {
                    controls = controls.child(button(
                        "models_clean_parts",
                        "清除下載暫存",
                        cx,
                        |this, cx| {
                            this.models.confirm = Some(Action::RemoveParts);
                            cx.notify();
                        },
                    ));
                }
                if data.ready > 0 {
                    controls = controls.child(button(
                        "models_clean_files",
                        "移除本機模型",
                        cx,
                        |this, cx| {
                            this.models.confirm = Some(Action::RemoveModel);
                            cx.notify();
                        },
                    ));
                }
            }
            controls = controls.child(button("models_refresh", "重新整理", cx, |this, cx| {
                this.start_model_action(Action::Inventory, cx)
            }));
        }
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    if this.models.confirm.take().is_none() {
                        this.models.visible = false;
                    }
                    cx.notify();
                }
            }))
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family(UI_FONT)
            .flex()
            .flex_col()
            .child(div().px_6().py_3().bg(rgb(0xfffdf9)).flex().items_center().gap_3()
                .child(gui_journey::crew_logo())
                .child(div().font_weight(FontWeight::BOLD).child("AI 模型下載管理中心"))
                .child(div().flex_1().h_8().on_mouse_down(gpui::MouseButton::Left, gui_journey::drag_window))
                .child(button("models_back", "返回", cx, |this, cx| {
                    this.models.visible = false;
                    this.models.confirm = None;
                    cx.notify();
                })))
            .child(div().id("models_scroll").flex_1().min_h_0().overflow_y_scroll().p_6()
                .child(div().max_w(px(790.)).mx_auto().flex().flex_col().gap_4()
                    .child(div().rounded_md().bg(rgb(0xfffdf9)).p_5().flex().flex_col().gap_3()
                        .child(div().text_lg().font_weight(FontWeight::BOLD).child("Cohere Transcribe 2 · 本機語音辨識"))
                        .child(progress)
                        .child(capacity)
                        .child(div().text_color(rgb(0x6b584e)).child(status))
                        .child(controls)
                        .when_some(state.confirm, |card, action| {
                            let question = if action == Action::RemoveModel {
                                "要移除模型與下載暫存嗎？下次用影片做語音辨識時需要重新下載。"
                            } else {
                                "要清除未完成的下載嗎？已下載完成的模型檔案會保留。"
                            };
                            card.child(div().p_3().rounded_md().bg(rgb(0xf7e1cf)).flex().flex_col().gap_2()
                                .child(question)
                                .child(div().flex().gap_2()
                                    .child(button("models_confirm", "確認清除", cx, move |this, cx| this.start_model_action(action, cx)))
                                    .child(button("models_keep", "保留檔案", cx, |this, cx| {
                                        this.models.confirm = None;
                                        cx.notify();
                                    }))))
                        }))
                    .child(div().rounded_md().bg(rgb(0xfffdf9)).p_5().flex().flex_col().gap_2()
                        .child(div().text_lg().font_weight(FontWeight::BOLD).child("運算裝置"))
                        .children(["NVIDIA GPU（CUDA）", "AMD GPU（ROCm）", "CPU"].into_iter().zip(
                            state.devices.unwrap_or(["尚未測試"; 3])
                        ).map(|(name, status)| div().child(format!("{name}　·　{status}"))))
                        .when(!state.busy() && state.confirm.is_none(), |card| card
                            .child(div().flex().child(button("models_probe", "測試運算裝置", cx, |this, cx| this.start_model_action(Action::Probe, cx))))))))
    }
}
