use super::*;
use subtitle_crew::film::{self, Film};

pub fn basename(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[derive(Default)]
pub struct Lookup {
    filename: String,
    job: Option<Arc<AtomicBool>>,
    candidate: Option<Film>,
    stage: &'static str,
    attempted: bool,
}
impl Lookup {
    pub fn new(filename: String) -> Self {
        Self {
            filename,
            ..Default::default()
        }
    }
    pub fn open(&self) -> bool {
        self.job.is_some() || self.candidate.is_some()
    }
    fn stop(&mut self) {
        if let Some(job) = self.job.take() {
            job.store(true, Ordering::Relaxed);
        }
        self.candidate = None;
    }
}

enum LookupError {
    Cancelled,
    Input(&'static str),
    Failed(&'static str),
}

fn lookup(
    title: String,
    summary: String,
    job: &AtomicBool,
    progress: std::sync::mpsc::Sender<&'static str>,
) -> Result<Film, LookupError> {
    #[cfg(test)]
    if smoke_endpoint().is_some() {
        let mock = Film {
            title: "Moonlight Station".into(),
            year: Some(2025),
            source: "Wikipedia".into(),
            url: "https://en.wikipedia.org/wiki/Example".into(),
            summary: "A night guard and a young railway engineer meet at Moonlight Station on the last night of summer.".into(),
            hints: vec!["night guard".into(),"railway engineer".into(),"Moonlight Station".into()],
            ..Default::default()
        };
        let q = film::parse("Moonlight.Station.2025.mkv");
        let mut results = vec![mock.clone()];
        if std::env::var_os("SUBTRANS_SMOKE_AMBIGUOUS").is_some_and(|f| Path::new(&f).exists()) {
            results.push(mock);
        }
        return film::confident(&q, &results).ok_or(LookupError::Failed("無法確定是哪部影片"));
    }
    if job.load(Ordering::Relaxed) {
        return Err(LookupError::Cancelled);
    }
    let title = title.as_str();
    let summary = summary.as_str();
    if !summary.trim().is_empty() {
        let title = if title.contains("://") { "" } else { title };
        return film::user_film(title, summary).ok_or(LookupError::Input("片介過長或無效"));
    }
    let q = film::user_query(title).map_err(LookupError::Input)?;
    if q.title.trim().is_empty() {
        return Err(LookupError::Input("沒有明確片名"));
    }
    let model = film::local_model().map_err(|_| LookupError::Failed("本機模型未就緒"))?;
    let _ = progress.send("比對片名、年份和集數");
    let results = film::search(&q).map_err(|_| LookupError::Failed("暫時查不到介紹"))?;
    let mut matched =
        film::confident(&q, &results).ok_or(LookupError::Failed("無法確定是哪部影片"))?;
    if job.load(Ordering::Relaxed) {
        return Err(LookupError::Cancelled);
    }
    let _ = progress.send("本機 AI 正在核對介紹裡的名字和場景");
    film::enrich(&mut matched, &model);
    if !matched.usable() {
        return Err(LookupError::Failed("介紹裡沒有可靠的參考詞"));
    }
    Ok(matched)
}

impl Studio {
    pub fn should_offer_film(&self) -> bool {
        !self.no_file
            && !self.lookup.attempted
            && self.project.settings.advanced.review_v10
            && self.project.film.is_none()
            && self.can_find_film()
            && self
                .project
                .cues
                .iter()
                .all(|cue| cue.translation.trim().is_empty())
    }
    pub fn skip_film(&mut self) {
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_SUBTITLE_ONLY");
        }
        self.lookup.attempted = true;
    }
    pub fn can_find_film(&self) -> bool {
        self.project.film.is_some()
            || (!self.lookup.filename.is_empty()
                && self
                    .project
                    .cues
                    .iter()
                    .any(|c| !c.locked && c.translation.trim().is_empty()))
    }
    pub fn film_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("film")
            .cursor_pointer()
            .px_2()
            .rounded_md()
            .bg(rgb(0xdef5ed))
            .text_color(rgb(0x075e4a))
            .child(if self.project.film.is_some() {
                "已套用片介 ▾"
            } else {
                "上網查片名再翻"
            })
            .on_click(cx.listener(|this, _, _, cx| this.find_film(cx)))
    }
    pub fn find_film(&mut self, cx: &mut Context<Self>) {
        if self.lookup.open()
            || self.cancel.is_some()
            || self.starting
            || self.flow.dialog.is_some()
        {
            return;
        }
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_FILM_LOOKUP");
        }
        if self.project.film.is_none() {
            self.open_editor("film_input", cx);
            return;
        }
        self.lookup.attempted = true;
        if let Some(film) = self.project.film.clone() {
            self.lookup.candidate = Some(film);
            cx.notify();
        }
    }

    pub fn start_film(&mut self, title: String, summary: String, cx: &mut Context<Self>) {
        self.lookup.attempted = true;
        let revision = self.revision;
        let job = Arc::new(AtomicBool::new(false));
        self.lookup.job = Some(job.clone());
        self.lookup.stage = "請輸入片名、連結或劇情介紹";
        self.flow.log(self.lookup.stage);
        cx.notify();
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = job.clone();
        let work = cx
            .background_executor()
            .spawn(async move { lookup(title, summary, &cancel, tx) });
        cx.spawn(async move |this, cx| {
            while !job.load(Ordering::Relaxed) {
                match rx.try_recv() {
                    Ok(label) => {
                        this.update(cx, |this, cx| {
                            this.lookup.stage = label;
                            this.flow.log(label);
                            cx.notify();
                        })
                        .ok();
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(80))
                            .await
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                }
            }
            let result = work.await;
            this.update(cx, |this, cx| {
                if !this
                    .lookup
                    .job
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &job))
                {
                    return;
                }
                this.lookup.job = None;
                if this.revision == revision {
                    match result {
                        Ok(film) => {
                            this.lookup.candidate = Some(film);
                            this.flow.log("比對完成，等待確認");
                        }
                        Err(LookupError::Cancelled) => {
                            this.status = "已取消片介輸入".into();
                            this.flow.log(this.status.clone());
                        }
                        Err(LookupError::Input(reason)) => {
                            this.lookup.attempted = false;
                            this.status = format!("{reason}，請重新輸入");
                            this.flow.log(this.status.clone());
                        }
                        Err(LookupError::Failed(reason)) => {
                            #[cfg(test)]
                            if smoke_endpoint().is_some() {
                                assert!(this.project.film.is_none());
                                eprintln!("SMOKE_NO_FILM");
                            }
                            this.status = format!("{reason}，只用字幕翻譯");
                            this.flow.log(this.status.clone());
                            this.start(false, cx);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn decide_film(&mut self, apply: bool, cx: &mut Context<Self>) {
        let translate = self.project.film.is_none();
        let changed = self.project.film.is_some() != apply;
        if apply {
            self.project.set_film(self.lookup.candidate.take());
            #[cfg(test)]
            if smoke_endpoint().is_some() {
                assert!(self.project.context_summary().contains("Moonlight Station"));
                eprintln!("SMOKE_FILM_APPLIED");
            }
            self.status = "已套用片介，僅供接下來的翻譯參考".into();
        } else {
            self.project.set_film(None);
            self.status = "只用字幕翻譯".into();
        }
        self.lookup.stop();
        self.flow.log(self.status.clone());
        if changed {
            self.revision += 1;
        }
        if translate {
            self.start(false, cx);
        }
        cx.notify();
    }
    fn close_film(&mut self, cx: &mut Context<Self>) {
        self.lookup.stop();
        self.flow.log("返回字幕，沒有變更片介");
        cx.notify();
    }
    pub fn film_page(&self, cx: &mut Context<Self>) -> Div {
        let current = self.project.film.is_some();
        let candidate = self.lookup.candidate.as_ref();
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => this.close_film(cx),
                    "enter" if this.lookup.candidate.is_some() => this.decide_film(true, cx),
                    _ => (),
                }
            }))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family("Noto Sans CJK TC")
            .child(
                div()
                    .w(px(790.))
                    .max_w_full()
                    .p_8()
                    .rounded_lg()
                    .bg(rgb(0xfffdf9))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xad452a))
                            .child("讀取影片   →   核對片名   →   翻譯字幕"),
                    )
                    .child(
                        div()
                            .on_mouse_down(gpui::MouseButton::Left, crate::gui_journey::drag_window)
                            .text_xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(if current {
                                "正在參考這部影片"
                            } else if candidate.is_some() {
                                "這是你要翻的影片嗎？"
                            } else {
                                self.lookup.stage
                            }),
                    )
                    .when_some(candidate, |view, f| {
                        let mut title = f.title.clone();
                        if let Some(y) = f.year {
                            title.push_str(&format!("   ({y})"));
                        }
                        if let (Some(s), Some(e)) = (f.season, f.episode) {
                            title.push_str(&format!("   第 {s} 季  第 {e} 集"));
                        }
                        view.child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .id("synopsis")
                                .max_h(px(120.))
                                .overflow_y_scroll()
                                .child(f.summary.clone()),
                        )
                        .child(div().text_sm().text_color(rgb(0x806d62)).truncate().child(
                            if f.url.is_empty() {
                                f.source.clone()
                            } else {
                                format!("{}  ·  {}", f.source, f.url)
                            },
                        ))
                        .when(!f.hints.is_empty(), |view| {
                            view.child(
                                div()
                                    .p_3()
                                    .rounded_md()
                                    .bg(rgb(0xe2f6ef))
                                    .text_color(rgb(0x13826f))
                                    .id("film_hints")
                                    .max_h(px(110.))
                                    .overflow_y_scroll()
                                    .child(format!("翻譯時參考   {}", f.hints.join("  ·  "))),
                            )
                        })
                        .child(
                            div()
                                .text_sm()
                                .child("片介只供理解台詞參考。已翻好的句子會保留。"),
                        )
                    })
                    .when(candidate.is_none(), |v| {
                        v.child(
                            div()
                                .h(px(180.))
                                .overflow_hidden()
                                .rounded_lg()
                                .child(crate::gui_cat::cat_scene(1, true)),
                        )
                        .child("只把你提供的片名和季集送到資料網站。自行提供介紹時不會上網。")
                    })
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .items_center()
                            .when(candidate.is_some(), |row| {
                                row.child(
                                    div()
                                        .id("confirm_film")
                                        .cursor_pointer()
                                        .px_4()
                                        .py_2()
                                        .rounded_md()
                                        .bg(rgb(0xad452a))
                                        .text_color(rgb(0xfffdf9))
                                        .child(if current {
                                            "保留，回到字幕"
                                        } else {
                                            "是這部，開始翻譯"
                                        })
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.decide_film(true, cx)
                                            }),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .id("skip_film")
                                    .cursor_pointer()
                                    .px_4()
                                    .py_2()
                                    .rounded_md()
                                    .bg(rgb(0xffe7cd))
                                    .child(if current {
                                        "移除片介"
                                    } else {
                                        "只用字幕翻譯"
                                    })
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.decide_film(false, cx)),
                                    ),
                            )
                            .when(!current, |row| {
                                row.child(
                                    div()
                                        .id("close_lookup")
                                        .cursor_pointer()
                                        .px_3()
                                        .py_2()
                                        .text_color(rgb(0x806d62))
                                        .child("取消")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.close_film(cx)),
                                        ),
                                )
                            }),
                    ),
            )
    }
}
