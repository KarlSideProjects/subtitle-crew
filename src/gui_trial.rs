use super::*;
use gpui::{Entity, FontWeight};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::PathBuf, sync::mpsc, time::Instant};
use subtitle_crew::{engine::TranslationEvent, model::Cue};

const LABELS: [&str; 2] = ["A", "B"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Choice {
    model: String,
    tuning: ModelTuning,
}

impl Choice {
    fn summary(&self) -> String {
        let value = |v: Option<f64>| v.map_or_else(|| "預設".into(), |v| v.to_string());
        let thinking = match (self.tuning.thinking, self.tuning.effort.as_deref()) {
            (Some(true), Some("low")) => "低",
            (Some(true), Some("medium")) => "中",
            (Some(true), Some("high")) => "高",
            (Some(true), _) => "開啟",
            (Some(false), _) => "關閉",
            _ => "自動",
        };
        format!(
            "溫度 {} · 取樣 {} · 重複用詞 {} · 重複次數 {} · 思考 {thinking}",
            value(self.tuning.temperature),
            value(self.tuning.top_p),
            value(self.tuning.presence_penalty),
            value(self.tuning.frequency_penalty),
        )
    }

    fn validate(&self) -> Result<(), String> {
        if self.model.trim().is_empty() || self.model.chars().any(char::is_control) {
            return Err("請填寫有效的模型名稱".into());
        }
        self.tuning
            .validate()
            .map_err(|_| "模型參數超出範圍".into())
    }
}

struct Form {
    name: Entity<gui_input::TextInput>,
    tuning: ModelTuning,
}

impl Form {
    fn choice(&self, cx: &App) -> Choice {
        Choice {
            model: self.name.read(cx).value().trim().into(),
            tuning: self.tuning.clone(),
        }
    }
}

#[derive(Default)]
struct Report {
    cues: Vec<Cue>,
    elapsed: Duration,
    tokens: Option<(u64, u64)>,
    complete: bool,
}

pub(super) struct Panel {
    forms: [Form; 2],
    first: Entity<gui_input::TextInput>,
    expanded: bool,
    edit: Option<usize>,
    choices: Option<[Choice; 2]>,
    sample: Vec<Cue>,
    reports: [Option<Report>; 2],
    busy: Option<Arc<AtomicBool>>,
    progress: String,
    notice: String,
    revision: u64,
}

impl Panel {
    pub(super) fn tuning(&self) -> Option<&ModelTuning> {
        self.edit.map(|slot| &self.forms[slot].tuning)
    }

    pub(super) fn replace_tuning(&mut self, tuning: ModelTuning) -> bool {
        if let Some(slot) = self.edit {
            self.forms[slot].tuning = tuning;
            return true;
        }
        false
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(stop) = &self.busy {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

fn preset_path(slot: usize) -> Result<PathBuf, String> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    let base = base
        .filter(|path| path.is_absolute())
        .ok_or("找不到本機設定資料夾")?;
    Ok(base
        .join("subtitle-crew")
        .join(format!("trial-{}.json", LABELS[slot])))
}

fn save_preset(path: &Path, choice: &Choice) -> Result<(), String> {
    choice.validate()?;
    let folder = path.parent().ok_or("找不到本機設定資料夾")?;
    fs::create_dir_all(folder).map_err(|_| "無法建立本機設定資料夾")?;
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(|_| "無法建立設定檔")?;
    let data = serde_json::to_vec(choice).map_err(|e| e.to_string())?;
    file.write_all(&data)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|_| "無法儲存設定檔")?;
    file.persist(path).map_err(|_| "無法更新設定檔")?;
    Ok(())
}

fn read_preset(path: &Path) -> Result<Choice, String> {
    let data = fs::read(path).map_err(|_| "找不到已儲存的設定")?;
    let choice: Choice = serde_json::from_slice(&data).map_err(|_| "設定檔格式不正確")?;
    choice.validate()?;
    Ok(choice)
}

fn sample(cues: &[Cue], first: &str, expanded: bool) -> Result<Vec<Cue>, &'static str> {
    let id = first
        .trim()
        .parse::<usize>()
        .map_err(|_| "請輸入第一句的字幕編號")?;
    let offset = cues
        .iter()
        .position(|cue| cue.id == id)
        .ok_or("找不到這個字幕編號")?;
    Ok(cues
        .iter()
        .skip(offset)
        .take(if expanded { 20 } else { 6 })
        .cloned()
        .map(|cue| Cue {
            translation: String::new(),
            locked: false,
            version: 0,
            ..cue
        })
        .collect())
}

fn config(project: &Project, choice: Choice, endpoint: String) -> engine::TranslationConfig {
    let limits = subtitle_crew::model::AdvancedSettings {
        hybrid_draft: false,
        tuning: choice.tuning,
        ..project.settings.advanced.clone()
    };
    engine::TranslationConfig {
        terms: limits.terms.clone(),
        characters: limits.characters.clone(),
        summary: project.context_summary(),
        instructions: limits.instructions.clone(),
        max_batch_chars: limits.max_batch_chars,
        max_output_tokens: if (limits.review_v10 || limits.v11.quality > 0)
            && limits.max_output_tokens == 2048
        {
            4096
        } else {
            limits.max_output_tokens
        },
        review_endpoint: endpoint.clone(),
        review_model: choice.model.clone(),
        review_key: String::new(),
        endpoint,
        model: choice.model,
        key: String::new(),
        limits,
        manual_review: Default::default(),
    }
}

fn run_sample(
    cues: Vec<Cue>,
    config: engine::TranslationConfig,
    mode: Mode,
    stop: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> Report {
    let project = Arc::new(Mutex::new(Project {
        cues,
        settings: subtitle_crew::model::Settings {
            endpoint: config.endpoint.clone(),
            model: config.model.clone(),
            advanced: config.limits.clone(),
        },
        ..Default::default()
    }));
    let begin = Instant::now();
    let job = engine::start_translation_only(project.clone(), config, mode);
    let mut tokens = None;
    let done = loop {
        if stop.load(Ordering::Relaxed) {
            job.cancel.store(true, Ordering::Relaxed);
            break false;
        }
        match job.events.recv_timeout(Duration::from_millis(80)) {
            Ok(TranslationEvent::TranslationProgress {
                translated, total, ..
            }) => progress(translated, total),
            Ok(TranslationEvent::Usage {
                prompt_tokens,
                completion_tokens,
                ..
            }) if prompt_tokens > 0 || completion_tokens > 0 => {
                tokens = Some((prompt_tokens, completion_tokens));
            }
            Ok(TranslationEvent::Finished) => break true,
            Err(mpsc::RecvTimeoutError::Disconnected) => break false,
            _ => {}
        }
    };
    let state = project.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(usage) = state
        .runs
        .last()
        .filter(|usage| usage.prompt_tokens > 0 || usage.completion_tokens > 0)
    {
        tokens = Some((usage.prompt_tokens, usage.completion_tokens));
    }
    Report {
        complete: done
            && state
                .cues
                .iter()
                .all(|cue| !cue.translation.trim().is_empty()),
        cues: state.cues.clone(),
        elapsed: begin.elapsed(),
        tokens,
    }
}

enum Event {
    Progress(usize, usize, usize),
    Report(usize, Report),
    Done,
    AuthCancelled,
}

fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    primary: bool,
    cx: &mut Context<Studio>,
    run: impl Fn(&mut Studio, &mut Window, &mut Context<Studio>) + Copy + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .tab_index(0)
        .px_3()
        .py_2()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .bg(rgb(if primary { 0xad452a } else { 0xf4e6d5 }))
        .text_color(rgb(if primary { 0xffffff } else { 0x5c382d }))
        .focus_visible(|button| button.bg(rgb(0x126250)).text_color(rgb(0xffffff)))
        .child(label.into())
        .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if !event.keystroke.modifiers.modified()
                && matches!(event.keystroke.key.as_str(), "enter" | "space")
            {
                run(this, window, cx);
                cx.stop_propagation();
            }
        }))
}

fn input(input: &Entity<gui_input::TextInput>) -> Div {
    div()
        .w_full()
        .min_w_0()
        .px_2()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(0xdbc6b4))
        .child(input.clone())
}

impl Studio {
    pub(super) fn open_trial(&mut self, cx: &mut Context<Self>) {
        if self.project.cues.is_empty()
            || self.cancel.is_some()
            || self.starting
            || self.flow.dialog.is_some()
            || self.series_panel.busy
        {
            return;
        }
        if self.trial.is_none() {
            let form = |cx: &mut Context<Self>| Form {
                name: cx.new(|cx| {
                    gui_input::TextInput::new(self.project.settings.model.clone(), false, cx)
                }),
                tuning: self.project.settings.advanced.tuning.clone(),
            };
            let offset = if self.selected > 0 {
                self.selected.min(self.project.cues.len() - 1)
            } else {
                self.project.cues.len().saturating_sub(6) / 2
            };
            let first = self.project.cues[offset].id.to_string();
            self.trial = Some(Panel {
                forms: [form(cx), form(cx)],
                first: cx.new(|cx| gui_input::TextInput::new(first, false, cx)),
                expanded: false,
                edit: None,
                choices: None,
                sample: Vec::new(),
                reports: Default::default(),
                busy: None,
                progress: String::new(),
                notice: String::new(),
                revision: self.revision,
            });
        }
        cx.notify();
    }

    fn try_trial(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(panel) = self.trial.as_mut().filter(|panel| panel.busy.is_none()) else {
            return Ok(());
        };
        if self.revision != panel.revision {
            return Err("專案已改變，請重新開啟試譯".into());
        }
        let endpoint = subtitle_crew::film::model_chat_endpoint(&self.project.settings.endpoint)
            .map_err(|_| "請先在翻譯設定填好模型服務網址")?;
        let choices = panel.forms.each_ref().map(|form| form.choice(cx));
        for choice in &choices {
            choice.validate()?;
        }
        let cues = sample(
            &self.project.cues,
            &panel.first.read(cx).value(),
            panel.expanded,
        )?;
        panel.sample = cues.clone();
        panel.choices = Some(choices.clone());
        panel.reports = Default::default();
        panel.edit = None;
        let stop = Arc::new(AtomicBool::new(false));
        panel.busy = Some(stop.clone());
        panel.notice.clear();

        let local = reqwest::Url::parse(&endpoint)
            .is_ok_and(|url| matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")));
        panel.progress = if local {
            format!("將試譯 {} 句", cues.len())
        } else {
            "等候輸入 API 金鑰".into()
        };
        let mut configs = choices.map(|choice| config(&self.project, choice, endpoint.clone()));
        let mode = self.mode;
        let (tx, rx) = mpsc::channel();
        let cancel = stop.clone();
        cx.background_executor()
            .spawn(async move {
                if !local {
                    let Some(key) = dialog(&["--password", "--title=輸入 API 金鑰"]) else {
                        let _ = tx.send(Event::AuthCancelled);
                        return;
                    };
                    for cfg in &mut configs {
                        cfg.key.clone_from(&key);
                        cfg.review_key.clone_from(&key);
                    }
                }
                for (slot, config) in configs.into_iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let _ = tx.send(Event::Progress(slot, 0, cues.len()));
                    let report = run_sample(cues.clone(), config, mode, &cancel, |done, total| {
                        let _ = tx.send(Event::Progress(slot, done, total));
                    });
                    let _ = tx.send(Event::Report(slot, report));
                }
                let _ = tx.send(Event::Done);
            })
            .detach();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let event = match rx.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => Event::Done,
            };
            let events = std::iter::once(event).chain(rx.try_iter());
            let finished = this
                .update(cx, |this, cx| {
                    let Some(panel) = this.trial.as_mut().filter(|panel| {
                        panel
                            .busy
                            .as_ref()
                            .is_some_and(|active| Arc::ptr_eq(active, &stop))
                    }) else {
                        return true;
                    };
                    for event in events {
                        match event {
                            Event::Progress(slot, done, total) => {
                                panel.progress =
                                    format!("方案 {} 正在試譯 · {done}/{total} 句", LABELS[slot]);
                            }
                            Event::Report(slot, report) => panel.reports[slot] = Some(report),
                            Event::Done | Event::AuthCancelled => {
                                panel.progress.clear();
                                panel.notice = if matches!(event, Event::AuthCancelled) {
                                    "已取消輸入金鑰"
                                } else if panel
                                    .reports
                                    .iter()
                                    .all(|r| r.as_ref().is_some_and(|r| r.complete))
                                {
                                    "兩組試譯完成"
                                } else {
                                    "有句子未取得譯文，請檢查模型、連線及用量設定後再試"
                                }
                                .into();
                                panel.busy = None;
                            }
                        }
                    }
                    cx.notify();
                    panel.busy.is_none()
                })
                .unwrap_or(true);
            if finished {
                return;
            }
        })
        .detach();
        Ok(())
    }

    fn stop_trial(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.trial {
            if let Some(stop) = panel.busy.take() {
                stop.store(true, Ordering::Relaxed);
                panel.progress.clear();
                panel.notice = "已停止。已送出的請求可能仍在服務端執行。".into();
                cx.notify();
                return;
            }
            if panel.edit.take().is_some() {
                cx.notify();
                return;
            }
        }
        self.trial = None;
        cx.notify();
    }

    fn use_trial(&mut self, slot: usize, cx: &mut Context<Self>) {
        let Some(panel) = self.trial.as_ref() else {
            return;
        };
        if panel.busy.is_some()
            || self.revision != panel.revision
            || !panel.reports[slot].as_ref().is_some_and(|r| r.complete)
        {
            return;
        }
        let Some(choices) = &panel.choices else {
            return;
        };
        let previous = self.project.clone();
        self.project.settings.model.clone_from(&choices[slot].model);
        self.project
            .settings
            .advanced
            .tuning
            .clone_from(&choices[slot].tuning);
        self.record_change(&previous, "採用試譯設定");
        self.revision += 1;
        self.restore_review();
        self.trial = None;
        self.status = format!("已套用方案 {} 的模型與參數", LABELS[slot]);
        cx.notify();
    }

    fn trial_preset(
        &mut self,
        slot: usize,
        save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.trial.as_mut().filter(|panel| panel.busy.is_none()) else {
            return;
        };
        let result = preset_path(slot).and_then(|path| {
            if save {
                save_preset(&path, &panel.forms[slot].choice(cx))
                    .map(|()| format!("已儲存方案 {} 的模型與參數", LABELS[slot]))
            } else {
                read_preset(&path).map(|choice| {
                    panel.forms[slot]
                        .name
                        .update(cx, |input, cx| input.set_value(&choice.model, window, cx));
                    panel.forms[slot].tuning = choice.tuning;
                    format!("已讀入方案 {} 的模型與參數", LABELS[slot])
                })
            }
        });
        panel.notice = result.unwrap_or_else(|error| error);
        cx.notify();
    }

    pub(super) fn trial_page(&self, cx: &mut Context<Self>) -> Div {
        let panel = self.trial.as_ref().expect("trial page");
        let busy = panel.busy.is_some();
        let mut body = div().flex().flex_col().gap_3().pb_4();
        if let Some(slot) = panel.edit {
            body = body
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(format!("調整方案 {}", LABELS[slot])),
                )
                .child(self.model_controls(cx))
                .child(button(
                    "trial_edit_done",
                    "回到試譯",
                    true,
                    cx,
                    |this, _, cx| this.stop_trial(cx),
                ));
        } else {
            body = body
                .child(div().text_sm().child("用目前的模型服務比較同一段原文。試譯會送出這段原文與翻譯設定。兩組各自計算用量，結果不會寫入專案。"))
                .when(self.project.settings.advanced.hybrid_draft, |view| {
                    view.child(div().text_sm().child("試譯使用內建初譯。整片的混合初翻有自己的設定。"))
                })
                .when(!busy, |view| view.child(div().flex().items_center().flex_wrap().gap_2()
                    .child(div().text_sm().child("從第"))
                    .child(div().w(px(104.)).child(input(&panel.first)))
                    .child(div().text_sm().child(if panel.expanded { "句起，連續試譯最多 20 句" } else { "句起，連續試譯最多 6 句" }))
                    .child(button("trial_expand", if panel.expanded {"試 6 句"} else {"多試幾句"}, false, cx, |this, _, cx| {
                        if let Some(panel) = &mut this.trial { panel.expanded = !panel.expanded; }
                        cx.notify();
                    }))))
                .child(div().flex().gap_3().children(panel.forms.iter().enumerate().map(|(slot, form)| {
                    div().flex_1().min_w_0().rounded_lg().bg(rgb(0xfffdf9)).p_3().flex().flex_col().gap_2()
                        .child(div().font_weight(FontWeight::BOLD).child(format!("方案 {} · 模型名稱", LABELS[slot])))
                        .when(!busy, |card| card.child(input(&form.name))
                            .child(div().flex().flex_wrap().gap_1()
                                .child(button(("trial_tuning", slot), "調整參數", false, cx, move |this, _, cx| {
                                    if let Some(panel) = &mut this.trial { panel.edit = Some(slot); }
                                    cx.notify();
                                }))
                                .child(button(("trial_save", slot), "儲存設定", false, cx, move |this, window, cx| this.trial_preset(slot, true, window, cx)))
                                .child(button(("trial_load", slot), "讀取設定", false, cx, move |this, window, cx| this.trial_preset(slot, false, window, cx)))))
                        .when(busy, |card| card.child(panel.choices.as_ref().map_or_else(String::new, |choices| choices[slot].model.clone())))
                })))
                .child(div().flex().items_center().flex_wrap().gap_3()
                    .when(!busy, |row| row.child(button("trial_start", "比較 A 與 B", true, cx, |this, _, cx| {
                        if let Err(error) = this.try_trial(cx) {
                            if let Some(panel) = &mut this.trial { panel.notice = error; }
                        }
                        cx.notify();
                    })))
                    .when(busy, |row| row.child(button("trial_stop", "停止試譯", false, cx, |this, _, cx| this.stop_trial(cx)))
                        .child(div().child(panel.progress.clone())))
                    .when(!panel.notice.is_empty(), |row| row.child(div().min_w_0().text_sm().child(panel.notice.clone()))))
                .when_some(panel.choices.as_ref(), |view, choices| {
                    view.child(div().flex().gap_3().children(panel.reports.iter().enumerate().map(|(slot, report)| {
                        div().flex_1().min_w_0().rounded_lg().bg(rgb(0xffead8)).p_3().flex().flex_col().gap_2()
                            .child(div().font_weight(FontWeight::BOLD).child(format!("{} · {}", LABELS[slot], choices[slot].model)))
                            .child(div().text_sm().child(choices[slot].summary()))
                            .when_some(report.as_ref(), |card, report| {
                                let usage = report.tokens.map_or_else(|| "模型未回報用量".into(),
                                    |(input, output)| format!("已回報 Token · 輸入 {input} · 輸出 {output}"));
                                card.child(div().text_sm().child(format!("耗時 {:.1} 秒 · {usage}", report.elapsed.as_secs_f64())))
                                    .when(!busy && report.complete, |card| card.child(button(("trial_apply", slot),
                                        format!("採用 {} 的設定", LABELS[slot]), true, cx, move |this, _, cx| this.use_trial(slot, cx))))
                            })
                    })))
                })
                .children(panel.sample.iter().enumerate().map(|(index, cue)| {
                    div().rounded_lg().bg(rgb(0xfffdf9)).p_3().flex().flex_col().gap_2()
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child(format!("第 {} 句 · {}", cue.id, cue.original)))
                        .child(div().flex().gap_3().children(panel.reports.iter().enumerate().map(|(slot, report)| {
                            let translation = report.as_ref().and_then(|r| r.cues.get(index))
                                .map(|cue| cue.translation.trim()).filter(|text| !text.is_empty());
                            div().flex_1().min_w_0().child(format!("{}　{}", LABELS[slot], translation.unwrap_or("尚無譯文")))
                        })))
                }));
        }
        div()
            .size_full()
            .track_focus(&self.focus)
            .font_family(UI_FONT)
            .text_color(rgb(0x432d26))
            .bg(rgb(0xfff8ef))
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    if this.trial.as_ref().is_some_and(|panel| {
                        panel.first.read(cx).composing()
                            || panel
                                .forms
                                .iter()
                                .any(|form| form.name.read(cx).composing())
                    }) {
                        return;
                    }
                    this.stop_trial(cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .h(px(60.))
                    .px_6()
                    .bg(rgb(0xfffdf9))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(gui_journey::crew_logo())
                    .child(div().font_weight(FontWeight::BOLD).child("AI 試譯比較"))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .on_mouse_down(gpui::MouseButton::Left, gui_journey::drag_window),
                    )
                    .child(button(
                        "trial_back",
                        if busy { "停止" } else { "返回" },
                        false,
                        cx,
                        |this, _, cx| this.stop_trial(cx),
                    )),
            )
            .child(
                div()
                    .id("trial_content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_6()
                    .pt_3()
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;

    fn fixture() -> Project {
        Project {
            cues: (5..35)
                .map(|id| Cue {
                    id,
                    start_ms: id as u64 * 1_000,
                    end_ms: id as u64 * 1_000 + 900,
                    original: format!("This is a synthetic subtitle {id}."),
                    translation: format!("保留正式譯文 {id}"),
                    version: 5,
                    locked: true,
                })
                .collect(),
            ..Default::default()
        }
    }

    fn choice(model: &str, temperature: f64) -> Choice {
        Choice {
            model: model.into(),
            tuning: ModelTuning {
                temperature: Some(temperature),
                ..Default::default()
            },
        }
    }

    #[test]
    fn sample_limits_scope_and_preset_contains_only_model_and_parameters() {
        let project = fixture();
        assert!(sample(&project.cues, "4", false).is_err());
        assert_eq!(
            sample(&project.cues, "10", false)
                .unwrap()
                .iter()
                .map(|cue| cue.id)
                .collect::<Vec<_>>(),
            [10, 11, 12, 13, 14, 15]
        );
        assert_eq!(sample(&project.cues, "10", true).unwrap().len(), 20);
        assert_eq!(sample(&project.cues, "33", true).unwrap().len(), 2);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.json");
        let selected = choice("model-a", 0.2);
        save_preset(&path, &selected).unwrap();
        assert_eq!(read_preset(&path).unwrap(), selected);
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 2);
        assert!(save_preset(&path, &choice("model-a", 20.)).is_err());
        assert_eq!(read_preset(&path).unwrap(), selected);
    }

    #[test]
    fn trial_sends_selected_model_parameters_and_preserves_the_project() {
        let project = fixture();
        let before = serde_json::to_vec(&project).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let (tx, rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            for expected in ["model-a", "model-b"] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                let mut input = BufReader::new(&mut stream);
                let mut length = None;
                loop {
                    let mut line = String::new();
                    assert!(input.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = Some(value.trim().parse::<usize>().unwrap());
                    }
                }
                let mut body = vec![0; length.unwrap()];
                input.read_exact(&mut body).unwrap();
                let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let prompt = req["messages"][0]["content"].as_str().unwrap();
                let (_, rows) = prompt.rsplit_once("Subtitles: ").unwrap();
                let rows: Vec<serde_json::Value> = serde_json::from_str(rows).unwrap();
                assert_eq!(rows.len(), 6);
                assert!(rows[0]["text"].as_str().unwrap().contains("subtitle 11."));
                let translations:Vec<_> = rows.iter().map(|row| serde_json::json!({"index":row["index"], "translation": if expected == "model-a" {"模擬試譯甲"} else {"模擬試譯乙"}})).collect();
                let body = serde_json::json!({"choices":[{"message":{"content":serde_json::to_string(&translations).unwrap()}}], "usage":{"prompt_tokens":42,"completion_tokens":16}}).to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                tx.send((req["model"].clone(), req["temperature"].clone()))
                    .unwrap();
            }
        });
        let cues = sample(&project.cues, "11", false).unwrap();
        let stop = AtomicBool::new(false);
        let a = run_sample(
            cues.clone(),
            config(&project, choice("model-a", 0.2), endpoint.clone()),
            Mode::Standard,
            &stop,
            |_, _| {},
        );
        let b = run_sample(
            cues,
            config(&project, choice("model-b", 0.3), endpoint),
            Mode::Standard,
            &stop,
            |_, _| {},
        );
        assert!(a.complete && b.complete);
        assert_eq!(a.tokens, Some((42, 16)));
        assert_eq!(b.tokens, Some((42, 16)));
        assert_ne!(a.cues[0].translation, b.cues[0].translation);
        assert_eq!(a.cues[0].start_ms, project.cues[6].start_ms);
        assert_eq!(before, serde_json::to_vec(&project).unwrap());
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            (serde_json::json!("model-a"), serde_json::json!(0.2))
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            (serde_json::json!("model-b"), serde_json::json!(0.3))
        );
        server.join().unwrap();
    }
}
