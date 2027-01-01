use super::*;
use gui_cat::{station_character, Motion};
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

pub(super) struct BackgroundGuide {
    pub(super) web: bool,
    pub(super) title: gpui::Entity<gui_input::TextInput>,
    batch: Option<usize>,
    review: Option<bool>,
}

impl BackgroundGuide {
    pub(super) fn new(cx: &mut Context<Studio>) -> Self {
        Self {
            web: false,
            title: cx.new(|cx| gui_input::TextInput::new(String::new(), false, cx)),
            batch: None,
            review: None,
        }
    }

    fn example_background(&self) -> &'static str {
        if self.web {
            "Last Inning（2025） · pitcher · baseball team"
        } else {
            "傑克是棒球隊的投手，正在打冠軍賽。"
        }
    }
}

const BATCH_EXAMPLES: [(&str, &str, &str, &str); 3] = [
    (
        "Jack is on the mound.",
        "What a pitch!",
        "這球投得真漂亮！",
        "前一句提到投手丘，這裡的 pitch 指投球。",
    ),
    (
        "Three strikes!",
        "He's out!",
        "他出局了！",
        "前一句提到三振，這裡的 out 指出局。",
    ),
    (
        "The bases are loaded.",
        "Jack walked him.",
        "傑克保送了他。",
        "在棒球比賽裡，walk 可以指投手保送打者。",
    ),
];

fn background_card(color: u32) -> Div {
    div()
        .bg(rgb(color))
        .rounded_lg()
        .px_3()
        .py_2()
        .flex()
        .flex_col()
        .gap_1()
}

fn background_label(text: &'static str) -> Div {
    div().font_weight(gpui::FontWeight::BOLD).child(text)
}

fn background_button(
    id: impl Into<gpui::ElementId>,
    label: impl IntoElement,
    active: bool,
    run: impl Fn(&mut Studio, &mut Window, &mut Context<Studio>) + Copy + 'static,
    cx: &mut Context<Studio>,
) -> Stateful<Div> {
    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .rounded_md()
        .px_3()
        .py_2()
        .bg(rgb(if active { 0xa53e25 } else { 0xf4ebde }))
        .text_color(rgb(if active { 0xffffff } else { 0x49372d }))
        .hover(|button| button.bg(rgb(if active { 0x8a3420 } else { 0xffe7cd })))
        .focus_visible(|button| button.bg(rgb(0x126250)).text_color(rgb(0xffffff)))
        .child(label)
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

fn background_arrow() -> Div {
    div()
        .flex_shrink_0()
        .text_xl()
        .text_color(rgb(0xa75a36))
        .child("→")
}

fn background_overview(guide: &BackgroundGuide) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(background_label("每一批字幕，AI 會一起看什麼？").text_size(px(20.)))
        .child("這是內建初譯的虛構範例。台詞和你確認的譯名優先。")
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            background_card(0xffebcf)
                                .child(background_label("每批帶入你確認的背景"))
                                .child(guide.example_background()),
                        )
                        .child(
                            background_card(0xf6efe4)
                                .child(background_label("翻譯規則與已確認的譯名"))
                                .child("用自然的繁中口語。Jack → 傑克"),
                        )
                        .child(
                            background_card(0xf6efe4)
                                .child(background_label("這批字幕與前後文"))
                                .child("Jack is on the mound.　What a pitch!"),
                        ),
                )
                .child(background_arrow())
                .child(
                    background_card(0xffebcf)
                        .w(px(202.))
                        .flex_shrink_0()
                        .items_center()
                        .text_center()
                        .child(station_character(2, px(82.), Motion::Still))
                        .child(background_label("一起交給 AI 初譯"))
                        .child("放進同一份提示詞")
                        .child(background_label("「這球投得真漂亮！」").text_color(rgb(0xa53e25))),
                )
                .child(background_arrow())
                .child(
                    background_card(0xe1f1e8)
                        .w(px(202.))
                        .flex_shrink_0()
                        .items_center()
                        .text_center()
                        .text_color(rgb(0x215b49))
                        .child(station_character(3, px(82.), Motion::Still))
                        .child(background_label("審校獨立核對"))
                        .child("啟用後對照原文與譯文")
                        .child(background_label("不帶入影片介紹。")),
                ),
        )
}

impl Studio {
    fn change_background_guide(
        &mut self,
        change: impl FnOnce(&mut BackgroundGuide),
        cx: &mut Context<Self>,
    ) {
        if let Some(guide) = self
            .inline_editor
            .as_mut()
            .and_then(|editor| editor.background.as_mut())
        {
            change(guide);
            cx.notify();
        }
    }

    fn change_background_source(&mut self, web: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.inline_editor.as_mut() else {
            return;
        };
        if editor.composing(cx) {
            return;
        }
        let Some(guide) = editor.background.as_mut() else {
            return;
        };
        let search = editor.second.as_ref().unwrap();
        guide.web = web;
        let input = if web { search } else { &editor.first };
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.status.clear();
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!(
                "SMOKE_BACKGROUND_SOURCE {}",
                if web { "web" } else { "own" }
            );
        }
        cx.notify();
    }

    pub(super) fn film_editor_page(
        &self,
        editor: &gui_edit::Editor,
        guide: &BackgroundGuide,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .size_full()
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family(UI_FONT)
            .px_5()
            .py_3()
            .flex()
            .flex_col()
            .gap_2()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        if this.inline_editor.as_ref().is_some_and(|editor| editor.composing(cx)) {
                            return;
                        }
                        this.inline_editor = None;
                        cx.notify();
                    }
                    "enter" if event.keystroke.modifiers.control => this.save_editor(cx),
                    "tab" => {
                        if event.keystroke.modifiers.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .id("background_content")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(940.))
                            .mx_auto()
                            .bg(rgb(0xfffdf9))
                            .rounded_lg()
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .pb_2()
                                    .border_b_1()
                                    .border_color(rgb(0xe9ddcc))
                                    .child(
                                        background_label("補充背景")
                                            .text_size(px(24.))
                                            .on_mouse_down(gpui::MouseButton::Left, crate::gui_journey::drag_window),
                                    )
                                    .child(
                                        div().flex().gap_2()
                                            .child(background_button("background_own", "自己寫介紹", !guide.web, |this, window, cx| {
                                                this.change_background_source(false, window, cx)
                                            }, cx))
                                            .child(background_button("background_web", "網路片介", guide.web, |this, window, cx| {
                                                this.change_background_source(true, window, cx)
                                            }, cx)),
                                    ),
                            )
                            .child(background_overview(guide))
                            .child(Self::background_examples(guide, cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .when(guide.web, |form| form
                                        .child(div().text_sm().child("按查詢才會送出片名等搜尋資料。程式會核對最多 6 個短詞，等你確認後才帶入每批初譯。查不到可靠片介時，會直接用字幕翻譯。"))
                                        .child(background_label("片名或影片連結"))
                                        .child(editor.second.as_ref().unwrap().clone()))
                                    .when(!guide.web, |form| form
                                        .child(div().text_sm().child("自己寫的介紹不會拿去查網站。確認後，整段介紹會隨每批初譯交給你選的模型。"))
                                        .child(
                                            div()
                                                .flex()
                                                .gap_3()
                                                .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                                                    .child(background_label("劇情介紹（最多 1,500 字）"))
                                                    .child(editor.first.clone()))
                                                .child(div().w(px(225.)).flex_shrink_0().flex().flex_col().gap_1()
                                                    .child(background_label("片名（選填）"))
                                                    .child(guide.title.clone())),
                                        )),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(940.))
                    .mx_auto()
                    .flex_shrink_0()
                    .bg(rgb(0xfffdf9))
                    .rounded_lg()
                    .p_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(background_button("inline_cancel", "取消（Esc）", false, |this, _, cx| {
                        this.inline_editor = None;
                        cx.notify();
                    }, cx))
                    .child(div().flex_1().min_w_0().text_sm().text_color(rgb(0x9b391f)).child(self.status.clone()))
                    .child(background_button("background_skip", "只用字幕翻譯", false, |this, _, cx| {
                        if this.editor_ready(cx) {
                            this.inline_editor = None;
                            this.decide_film(false, cx);
                        }
                    }, cx))
                    .child(background_button("inline_save", if guide.web {
                        "查詢網路片介（Ctrl+Enter）"
                    } else {
                        "核對介紹（Ctrl+Enter）"
                    }, true, |this, _, cx| this.save_editor(cx), cx)),
            )
    }

    fn background_examples(guide: &BackgroundGuide, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div().flex().gap_2().children(
                    [
                        (
                            "background_batches",
                            "換一批看例子",
                            guide.batch.is_some(),
                            true,
                        ),
                        (
                            "background_prompt",
                            "看簡化提示詞",
                            guide.review.is_some(),
                            false,
                        ),
                    ]
                    .into_iter()
                    .map(|(id, label, open, is_batch)| {
                        let mark = if open { "▾" } else { "▸" };
                        background_button(
                            id,
                            format!("{mark}　{label}"),
                            false,
                            move |this, _, cx| {
                                this.change_background_guide(
                                    |guide| {
                                        if is_batch {
                                            guide.batch = (!open).then_some(0);
                                        } else {
                                            guide.review = (!open).then_some(false);
                                        }
                                        #[cfg(test)]
                                        if smoke_endpoint().is_some() {
                                            let panel = if is_batch { "B" } else { "C" };
                                            eprintln!(
                                                "SMOKE_BACKGROUND_{panel} {}",
                                                if open { "closed" } else { "0" }
                                            );
                                        }
                                    },
                                    cx,
                                );
                            },
                            cx,
                        )
                        .flex_1()
                    }),
                ),
            )
            .when_some(guide.batch, |section, index| {
                section.child(Self::background_batches(guide, index, cx))
            })
            .when_some(guide.review, |section, review| {
                section.child(Self::background_prompt(guide, review, cx))
            })
    }

    fn background_batches(guide: &BackgroundGuide, index: usize, cx: &mut Context<Self>) -> Div {
        let (before, line, output, note) = BATCH_EXAMPLES[index];
        background_card(0xfff8ed)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(background_label("每批共用的背景"))
                    .child(
                        div().flex().gap_1().children(
                            ["第一批", "第二批", "第三批"].into_iter().enumerate().map(
                                |(i, label)| {
                                    background_button(
                                        ("background_batch", i),
                                        label,
                                        index == i,
                                        move |this, _, cx| {
                                            this.change_background_guide(
                                                |guide| {
                                                    guide.batch = Some(i);
                                                    #[cfg(test)]
                                                    if smoke_endpoint().is_some() {
                                                        eprintln!("SMOKE_BACKGROUND_B {i}");
                                                    }
                                                },
                                                cx,
                                            )
                                        },
                                        cx,
                                    )
                                },
                            ),
                        ),
                    ),
            )
            .child(background_card(0xffebcf).child(guide.example_background()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(format!("前一句　{before}")))
                            .child(background_label(line).text_lg()),
                    )
                    .child(background_arrow())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(station_character(2, px(52.), Motion::Still))
                            .child(
                                div()
                                    .min_w_0()
                                    .child(div().text_sm().child("可能譯法"))
                                    .child(background_label(output).text_lg()),
                            ),
                    ),
            )
            .child(div().text_sm().child(note))
    }

    fn background_prompt(guide: &BackgroundGuide, review: bool, cx: &mut Context<Self>) -> Div {
        let (before, line, output, _) = BATCH_EXAMPLES[guide.batch.unwrap_or(0)];
        let fields: &[(&str, &str)] = if review {
            &[
                ("審校任務", "對照原文與譯文，檢查有沒有漏掉或多加意思。"),
                ("影片背景", "這一步不附上片介。"),
                ("原文", line),
                ("待核對譯文", output),
            ]
        } else {
            &[
                ("翻譯規則", "翻成自然的繁體中文，只翻台詞。"),
                ("影片背景", guide.example_background()),
                ("已確認譯名", "Jack → 傑克"),
                ("前一句", before),
                ("待翻台詞", line),
            ]
        };
        background_card(0xfff8ed)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .children([false, true].into_iter().map(|is_review| {
                        let label = div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(station_character(
                                if is_review { 3 } else { 2 },
                                px(37.),
                                Motion::Still,
                            ))
                            .child(if is_review {
                                "獨立審校（啟用時）"
                            } else {
                                "內建分批初譯"
                            });
                        background_button(
                            ("background_stage", usize::from(is_review)),
                            label,
                            review == is_review,
                            move |this, _, cx| {
                                this.change_background_guide(
                                    |guide| {
                                        guide.review = Some(is_review);
                                        #[cfg(test)]
                                        if smoke_endpoint().is_some() {
                                            eprintln!(
                                                "SMOKE_BACKGROUND_C {}",
                                                usize::from(is_review)
                                            );
                                        }
                                    },
                                    cx,
                                )
                            },
                            cx,
                        )
                    })),
            )
            .children(fields.iter().map(|(label, value)| {
                div()
                    .flex()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if *label == "影片背景" {
                        0xffebcf
                    } else {
                        0xfffdf9
                    }))
                    .child(background_label(label).w(px(104.)).flex_shrink_0())
                    .child(div().flex_1().min_w_0().child(*value))
            }))
    }
}

enum LookupError {
    Cancelled,
    Failed(&'static str),
}

fn lookup(
    q: film::Query,
    job: &AtomicBool,
    progress: std::sync::mpsc::Sender<&'static str>,
) -> Result<Film, LookupError> {
    if job.load(Ordering::Relaxed) {
        return Err(LookupError::Cancelled);
    }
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
        let mut results = vec![mock.clone()];
        if std::env::var_os("SUBTRANS_SMOKE_AMBIGUOUS").is_some_and(|f| Path::new(&f).exists()) {
            results.push(mock);
        }
        return film::confident(&q, &results).ok_or(LookupError::Failed("無法確定是哪部影片"));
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
    pub fn can_find_film(&self) -> bool {
        self.project.film.is_some()
            || (!self.lookup.filename.is_empty()
                && self
                    .project
                    .cues
                    .iter()
                    .any(|c| !c.locked && c.translation.trim().is_empty()))
    }
    pub fn film_button(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let applied = self.project.film.is_some();
        div()
            .id(id)
            .cursor_pointer()
            .flex_shrink_0()
            .text_sm()
            .text_color(rgb(if applied { 0x075e4a } else { 0x806d62 }))
            .child(if applied {
                "補充背景（已套用） ▾"
            } else {
                "補充背景（選填）"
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
        if let Some(film) = self.project.film.clone() {
            self.lookup.candidate = Some(film);
            cx.notify();
        }
    }

    pub(super) fn submit_film(
        &mut self,
        web: bool,
        summary: String,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let error = if web {
            match film::user_query(&title) {
                Ok(q) if !q.title.trim().is_empty() => {
                    self.inline_editor = None;
                    self.start_film(q, cx);
                    return;
                }
                Ok(_) => "請輸入明確片名",
                Err(error) => error,
            }
        } else if let Some(film) =
            film::user_film(if title.contains("://") { "" } else { &title }, &summary)
        {
            self.inline_editor = None;
            self.show_film_candidate(film, cx);
            return;
        } else {
            "請檢查片名（最多 180 字）與劇情介紹（最多 1,500 字）"
        };
        self.status = error.into();
        cx.notify();
    }

    fn show_film_candidate(&mut self, film: Film, cx: &mut Context<Self>) {
        self.flow.log(if film.source == "使用者提供" {
            "介紹已就緒，等待確認"
        } else {
            "比對完成，等待確認"
        });
        self.lookup.candidate = Some(film);
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_FILM_READY");
        }
        cx.notify();
    }

    fn start_film(&mut self, q: film::Query, cx: &mut Context<Self>) {
        let revision = self.revision;
        let job = Arc::new(AtomicBool::new(false));
        self.lookup.job = Some(job.clone());
        self.lookup.stage = "準備查詢網路片介";
        self.flow.log(self.lookup.stage);
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_BACKGROUND_LOOKUP");
        }
        cx.notify();
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = job.clone();
        let work = cx
            .background_executor()
            .spawn(async move { lookup(q, &cancel, tx) });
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
                        Ok(film) => this.show_film_candidate(film, cx),
                        Err(LookupError::Cancelled) => {
                            this.status = "已取消片介輸入".into();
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
                assert!(self.project.film.as_ref().is_some_and(Film::usable));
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
            .font_family(UI_FONT)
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
                            } else if candidate.is_some_and(|film| film.source == "使用者提供")
                            {
                                "確認你寫的介紹"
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
                        .child(div().text_sm().child(
                            if f.source == "使用者提供" {
                                "確認後，整段介紹會隨每批初譯交給你選的模型。已翻好的句子會保留。"
                            } else {
                                "初譯背景只帶入片名、年份和上方的參考詞。已翻好的句子會保留。"
                            },
                        ))
                    })
                    .when(candidate.is_none(), |v| {
                        v.child(
                            div()
                                .h(px(180.))
                                .overflow_hidden()
                                .rounded_lg()
                                .child(crate::gui_cat::cat_scene(1, true)),
                        )
                        .child("查詢只使用你提供的片名、年份和季集。")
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
                                        } else if candidate
                                            .is_some_and(|film| film.source == "使用者提供")
                                        {
                                            "套用背景，開始翻譯"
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
