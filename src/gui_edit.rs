use super::*;
use subtitle_crew::model::Cue;

type BatchChange = (usize, u64, String, String);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModelRequest {
    Automatic,
    Retry,
    WithKey,
}

#[derive(Default)]
enum ModelList {
    #[default]
    EmptyUrl,
    InvalidUrl(String),
    Loading,
    Ready(Vec<String>),
    Failed(String),
}

struct ModelPicker {
    endpoint: String,
    list: ModelList,
    _url_observer: gpui::Subscription,
    // Dropping the task cancels the debounce and discards late responses.
    task: Option<gpui::Task<()>>,
}

fn batch_preview(project: &Project, from: &str, to: &str) -> Result<Vec<BatchChange>, String> {
    if from.is_empty() {
        return Err("尋找文字不可為空".into());
    }
    let changes: Vec<_> = project
        .cues
        .iter()
        .filter(|c| !c.locked && c.translation.contains(from))
        .map(|c| {
            (
                c.id,
                c.version,
                c.translation.replace(from, to),
                c.translation.clone(),
            )
        })
        .collect();
    if changes.is_empty() {
        return Err("沒有符合的字幕".into());
    }
    Ok(changes)
}

fn apply_batch(project: &Project, changes: &[BatchChange]) -> Result<Project, String> {
    let mut updated = project.clone();
    if changes.iter().all(|(id, version, text, _)| {
        engine::apply_translation(&mut updated, *id, *version, text.clone())
    }) {
        updated
            .series
            .manual_cues
            .extend(changes.iter().map(|(id, _, _, _)| *id));
        Ok(updated)
    } else {
        Err("字幕已保留、資料過期或版本已達上限".into())
    }
}

pub struct Editor {
    kind: &'static str,
    pub(super) repair_target: Option<(usize, u64)>,
    pub first: gpui::Entity<gui_input::TextInput>,
    pub(super) second: Option<gpui::Entity<gui_input::TextInput>>,
    revision: u64,
    preview: Option<Vec<BatchChange>>,
    model_picker: Option<ModelPicker>,
    pub needs_focus: bool,
    pub(super) tuning: Option<ModelTuning>,
    tuning_open: bool,
    pub(super) background: Option<gui_film::BackgroundGuide>,
}

impl Editor {
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.first.read(cx).composing()
            || self
                .second
                .as_ref()
                .is_some_and(|input| input.read(cx).composing())
            || self
                .background
                .as_ref()
                .is_some_and(|guide| guide.title.read(cx).composing())
    }

    fn model_query_matches(
        &self,
        url: &gpui::Entity<gui_input::TextInput>,
        endpoint: &str,
        cx: &App,
    ) -> bool {
        self.first == *url && self.first.read(cx).value().trim() == endpoint
    }
}

pub(super) fn initial_draft<'a>(
    project: &'a Project,
    cue: &Cue,
    legacy: impl FnOnce() -> Option<&'a Cue>,
) -> Option<&'a str> {
    project
        .initial_drafts
        .get(&cue.id)
        .map(String::as_str)
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            let draft = legacy()?;
            (same_source(draft, cue) && !draft.translation.trim().is_empty())
                .then_some(draft.translation.as_str())
        })
}

pub(super) fn same_source(left: &Cue, right: &Cue) -> bool {
    left.id == right.id
        && left.start_ms == right.start_ms
        && left.end_ms == right.end_ms
        && left.original == right.original
}

impl Studio {
    pub(super) fn repair_editor_target(&self) -> Option<usize> {
        self.inline_editor.as_ref()?.repair_target.map(|(id, _)| id)
    }

    pub(super) fn close_repair_editor(&mut self, cx: &mut Context<Self>) {
        if self.inline_editor.as_ref().is_some_and(|editor| {
            editor.repair_target.is_some() && !editor.first.read(cx).composing()
        }) {
            self.inline_editor = None;
            self.status.clear();
            cx.notify();
        }
    }

    pub(super) fn can_edit_translation(&self, index: usize) -> bool {
        self.project.cues.get(index).is_some_and(|cue| {
            !cue.locked
                || (self.final_review.is_some()
                    && self
                        .project
                        .original_baseline
                        .as_ref()
                        .and_then(|base| base.get(index))
                        .is_some_and(|src| src.id == cue.id && !src.locked)
                    && self.project.history.iter().rev().any(|edit| {
                        edit.cue_id == cue.id
                            && edit.version.checked_add(2) == Some(cue.version)
                            && edit.replacement == cue.translation
                    }))
        })
    }

    pub fn open_editor(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        if self.repair_editor_target().is_some() {
            return;
        }
        let repair_target = if kind == "edit" && self.repair_visible() {
            let Some(cue) = self.project.cues.get(self.selected).filter(|cue| {
                !cue.locked
                    && cue.translation.trim().is_empty()
                    && self.project.repair_ids.contains(&cue.id)
            }) else {
                return;
            };
            Some((cue.id, cue.version))
        } else {
            None
        };
        let (first, second, multiline) = match kind {
            "edit" => match self.project.cues.get(self.selected) {
                Some(cue) if self.can_edit_translation(self.selected) => {
                    let options = self.project.translation_options.get(&cue.id);
                    let text = match options.and_then(|options| options.first()) {
                        Some(option) if repair_target.is_some() => option.clone(),
                        _ => cue.translation.clone(),
                    };
                    (text, None, true)
                }
                _ => {
                    self.status = "這句已保留或不存在".into();
                    cx.notify();
                    return;
                }
            },
            "final_reason" => (String::new(), None, true),
            "film_input" => (String::new(), Some(String::new()), true),
            "glossary_details" => (gui_glossary::details(&self.project), None, true),
            "edit_names" => (gui_glossary::names_text(&self.project), None, true),
            "confirm_names" | "confirm_glossary" => {
                (gui_glossary::confirmation_text(&self.project), None, true)
            }
            "batch" => (String::new(), Some(String::new()), false),
            "settings" => (
                self.project.settings.endpoint.clone(),
                Some(self.project.settings.model.clone()),
                false,
            ),
            "advanced" => (
                serde_json::to_string_pretty(&advanced_preset(&self.project.settings.advanced))
                    .unwrap_or_default(),
                None,
                true,
            ),
            "review_model" => (self.review_model.clone(), None, false),
            "v11_story_model" => (
                self.project.settings.advanced.v11.story_model.clone(),
                None,
                false,
            ),
            "v11_editor_model" => (
                self.project.settings.advanced.v11.editor_model.clone(),
                None,
                false,
            ),
            "v11_judge_model" => (
                self.project.settings.advanced.v11.judge_model.clone(),
                None,
                false,
            ),
            _ => return,
        };
        let first = cx.new(|cx| {
            let input = gui_input::TextInput::new(first, multiline, cx);
            if kind == "settings" {
                input.with_placeholder("例如 http://127.0.0.1:8080")
            } else if kind == "film_input" {
                input
                    .with_placeholder("簡單寫下角色、故事發生在哪裡，或他們正在做什麼")
                    .with_height(px(56.))
            } else if repair_target.is_some() {
                input
                    .with_placeholder("在這裡輸入譯文")
                    .with_height(px(90.))
            } else {
                input
            }
        });
        let second = second.map(|value| {
            cx.new(|cx| {
                let input = gui_input::TextInput::new(value, false, cx);
                if kind == "settings" {
                    input.with_placeholder("例如 qwen2.5:7b")
                } else if kind == "film_input" {
                    input.with_placeholder("輸入片名和年份，或貼上英文維基百科或 TMDB 的影片連結")
                } else {
                    input
                }
            })
        });
        let model_picker = (kind == "settings").then(|| ModelPicker {
            endpoint: String::new(),
            list: ModelList::default(),
            _url_observer: cx.observe(&first, |this, _, cx| {
                this.query_model_list(ModelRequest::Automatic, cx);
            }),
            task: None,
        });
        self.status.clear();
        self.inline_editor = Some(Editor {
            kind,
            repair_target,
            first,
            second,
            revision: self.revision,
            preview: None,
            tuning: model_picker
                .as_ref()
                .map(|_| self.project.settings.advanced.tuning.clone()),
            tuning_open: false,
            model_picker,
            needs_focus: true,
            background: (kind == "film_input").then(|| gui_film::BackgroundGuide::new(cx)),
        });
        if kind == "settings" {
            self.query_model_list(ModelRequest::Automatic, cx);
        }
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_INLINE {kind}");
        }
        cx.notify();
    }

    fn query_model_list(&mut self, request: ModelRequest, cx: &mut Context<Self>) {
        let Some(editor) = self.inline_editor.as_mut() else {
            return;
        };
        let Some(picker) = editor.model_picker.as_mut() else {
            return;
        };
        let url = editor.first.clone();
        let revision = editor.revision;
        let endpoint = url.read(cx).value().trim().to_owned();
        if request == ModelRequest::Automatic && endpoint == picker.endpoint {
            return;
        }
        if request != ModelRequest::Automatic {
            editor.needs_focus = true;
        }
        picker.task = None;
        picker.endpoint = endpoint.clone();
        if endpoint.is_empty() {
            picker.list = ModelList::EmptyUrl;
        } else if let Err(error) = subtitle_crew::film::model_chat_endpoint(&endpoint) {
            picker.list = ModelList::InvalidUrl(error);
        } else {
            picker.list = ModelList::Loading;
            picker.task = Some(cx.spawn(async move |this, cx| {
                let background = cx.background_executor().clone();
                if request == ModelRequest::Automatic {
                    background.timer(Duration::from_millis(450)).await;
                }
                let key = if request == ModelRequest::WithKey {
                    background
                        .spawn(async {
                            dialog(&["--password", "--title=輸入 API 金鑰查詢模型"])
                        })
                        .await
                } else {
                    None
                };
                let current = this.update(cx, |this, cx| {
                    this.revision == revision
                        && this
                            .inline_editor
                            .as_ref()
                            .is_some_and(|editor| editor.model_query_matches(&url, &endpoint, cx))
                });
                if !current.unwrap_or(false) {
                    return;
                }
                let result = if request == ModelRequest::WithKey
                    && key.as_ref().is_none_or(|k| k.trim().is_empty())
                {
                    Err("未輸入金鑰，仍可手動填寫模型名稱。".into())
                } else {
                    let endpoint = endpoint.clone();
                    background
                        .spawn(async move {
                            subtitle_crew::film::available_models(&endpoint, key.as_deref())
                        })
                        .await
                };
                this.update(cx, |this, cx| {
                    if this.revision != revision {
                        return;
                    }
                    let Some(picker) = this
                        .inline_editor
                        .as_mut()
                        .filter(|editor| editor.model_query_matches(&url, &endpoint, cx))
                        .and_then(|editor| editor.model_picker.as_mut())
                    else {
                        return;
                    };
                    picker.list = match result {
                        Ok(models) => ModelList::Ready(models),
                        Err(error) => ModelList::Failed(error),
                    };
                    cx.notify();
                })
                .ok();
            }));
        }
        cx.notify();
    }

    fn model_list_button(label: &'static str) -> Stateful<Div> {
        div()
            .id(label)
            .tab_index(0)
            .cursor_pointer()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(0xf4e6d5))
            .hover(|button| button.bg(rgb(0xffe7cd)))
            .focus_visible(|button| button.bg(rgb(0xffe7cd)))
            .child(label)
    }

    fn model_list(&self, editor: &Editor, picker: &ModelPicker, cx: &mut Context<Self>) -> Div {
        let pane = div().flex().flex_col().gap_2().text_sm();
        let can_retry = matches!(&picker.list, ModelList::Failed(_))
            || matches!(&picker.list, ModelList::Ready(models) if models.is_empty());
        let pane = match &picker.list {
            ModelList::EmptyUrl => pane.child("輸入服務網址後會自動查詢可用模型。"),
            ModelList::InvalidUrl(error) => pane.text_color(rgb(0xad452a)).child(error.clone()),
            ModelList::Loading => pane.child("查詢模型中…"),
            ModelList::Failed(error) => {
                pane.child(div().text_color(rgb(0xad452a)).child(error.clone()))
            }
            ModelList::Ready(models) if models.is_empty() => {
                pane.child("服務沒有列出可用模型。你也可以手動填寫模型名稱。")
            }
            ModelList::Ready(models) => {
                pane.child(format!("可用模型（{}）", models.len()))
                    .child(gui_files::InnerScroll(
                        div()
                            .id(("model_list", editor.first.entity_id()))
                            .max_h(px(192.))
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(0xdacabd))
                            .children(models.iter().enumerate().map(|(index, model)| {
                                let url = editor.first.clone();
                                let endpoint = picker.endpoint.clone();
                                let model = model.clone();
                                div()
                                    .id(("available_model", index))
                                    .tab_index(0)
                                    .cursor_pointer()
                                    .px_3()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(rgb(0xf4e6d5))
                                    .hover(|row| row.bg(rgb(0xf4e6d5)))
                                    .focus_visible(|row| row.bg(rgb(0xf4e6d5)))
                                    .whitespace_normal()
                                    .child(model.clone())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(input) = this
                                            .inline_editor
                                            .as_ref()
                                            .filter(|editor| {
                                                editor.model_query_matches(&url, &endpoint, cx)
                                            })
                                            .and_then(|editor| editor.second.as_ref())
                                        {
                                            input.update(cx, |input, cx| {
                                                input.set_value(&model, window, cx)
                                            });
                                            cx.notify();
                                        }
                                    }))
                            })),
                    ))
            }
        };
        pane.when(can_retry, |pane| {
            pane.child(div().flex().flex_wrap().gap_2().children([
                Self::model_list_button("重新查詢").on_click(cx.listener(|this, _, _, cx| {
                    this.query_model_list(ModelRequest::Retry, cx);
                })),
                Self::model_list_button("輸入金鑰查詢").on_click(cx.listener(|this, _, _, cx| {
                    this.query_model_list(ModelRequest::WithKey, cx);
                })),
            ]))
        })
    }

    pub(super) fn editor_ready(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(editor) = self.inline_editor.as_ref() else {
            return false;
        };
        if self.starting
            || (editor.repair_target.is_none()
                && (editor.revision != self.revision || self.cancel.is_some()))
        {
            self.status = "資料已變更，請重新開啟表單".into();
            cx.notify();
            return false;
        }
        if editor.composing(cx) {
            self.status = "請先完成輸入法選字".into();
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn save_editor(&mut self, cx: &mut Context<Self>) {
        if !self.editor_ready(cx) {
            return;
        }
        let editor = self.inline_editor.as_ref().unwrap();
        let repair_target = editor.repair_target;
        let kind = editor.kind;
        let first = editor.first.read(cx).value();
        let second = editor
            .second
            .as_ref()
            .map(|input| input.read(cx).value())
            .unwrap_or_default();
        if kind == "glossary_details" {
            self.inline_editor = None;
            cx.notify();
            return;
        }
        if kind == "final_reason" {
            if first.trim().is_empty() {
                self.status = "請填寫例外理由".into();
            } else if let Some(review) = &mut self.final_review {
                if let Some(finding) = review.report.findings.get(review.selected) {
                    review
                        .decisions
                        .retain(|d| d.id != finding.id || d.code != finding.code);
                    review
                        .decisions
                        .push(subtitle_crew::final_review::Decision {
                            id: finding.id,
                            code: finding.code.clone(),
                            reason: first,
                        });
                    let progress = self
                        .project
                        .final_review_progress
                        .get_or_insert_with(Default::default);
                    progress.digest.clone_from(&review.report.digest);
                    progress.decisions.clone_from(&review.decisions);
                    self.revision += 1;
                    self.inline_editor = None;
                    self.status = "已記錄例外理由；請儲存專案保留進度".into();
                }
            }
            cx.notify();
            return;
        }
        if let Some(guide) = &editor.background {
            let title = if guide.web {
                second
            } else {
                guide.title.read(cx).value()
            };
            self.submit_film(guide.web, first, title, cx);
            return;
        }
        if kind == "batch" && editor.preview.is_none() {
            match batch_preview(&self.project, &first, &second) {
                Ok(changes) => self.inline_editor.as_mut().unwrap().preview = Some(changes),
                Err(error) => self.status = error,
            }
            cx.notify();
            return;
        }
        let mut updated = self.project.clone();
        let result: Result<(), String> = if let Some((id, version)) = repair_target {
            let text = first.trim();
            if text.is_empty() {
                Err("請輸入譯文".into())
            } else if updated.repair_ids.contains(&id)
                && updated
                    .cues
                    .iter()
                    .any(|cue| cue.id == id && cue.translation.trim().is_empty())
                && engine::apply_translation(&mut updated, id, version, text.into())
            {
                updated.series.manual_cues.insert(id);
                Ok(())
            } else {
                Err("字幕已保留或資料過期".into())
            }
        } else {
            match kind {
                "edit" => {
                    let cue = updated.cues[self.selected].clone();
                    if self.final_review.is_some() && self.can_edit_translation(self.selected) {
                        if let Err(message) =
                            subtitle_crew::final_review::export_text(cue.id, &first)
                        {
                            self.status = message;
                            cx.notify();
                            return;
                        }
                        // 只在暫存副本解除上一次手改的保護，成功後重新鎖定。
                        updated.cues[self.selected].locked = false;
                    }
                    if engine::apply_translation(&mut updated, cue.id, cue.version, first) {
                        updated.series.manual_cues.insert(cue.id);
                        if self.final_review.is_some() && !engine::toggle_lock(&mut updated, cue.id)
                        {
                            self.status = "版本已達上限，無法鎖定這句".into();
                            cx.notify();
                            return;
                        }
                        Ok(())
                    } else {
                        Err("字幕已保留或資料過期".into())
                    }
                }
                "batch" => apply_batch(&updated, editor.preview.as_ref().unwrap()).map(|next| {
                    updated = next;
                }),
                "edit_names" => gui_glossary::apply_names(&mut updated, &first),
                "confirm_names" | "confirm_glossary" => {
                    gui_glossary::apply_rows(&mut updated, &first)
                }
                "settings" => subtitle_crew::film::model_chat_endpoint(&first).map(|endpoint| {
                    updated.settings.endpoint = endpoint;
                    updated.settings.model = second;
                    if let Some(tuning) = &editor.tuning {
                        updated.settings.advanced.tuning = tuning.clone();
                    }
                }),
                "advanced" => {
                    serde_json::from_str::<subtitle_crew::model::AdvancedSettings>(&first)
                        .map_err(|e| e.to_string())
                        .and_then(|advanced| {
                            advanced.tuning.validate()?;
                            apply_advanced_preset(&mut updated, advanced);
                            Ok(())
                        })
                }
                "review_model" => {
                    updated.settings.advanced.review_model = first;
                    Ok(())
                }
                "v11_story_model" => {
                    updated.settings.advanced.v11.story_model = first;
                    Ok(())
                }
                "v11_editor_model" => {
                    updated.settings.advanced.v11.editor_model = first;
                    Ok(())
                }
                "v11_judge_model" => {
                    updated.settings.advanced.v11.judge_model = first;
                    Ok(())
                }
                _ => return,
            }
        };
        match result {
            Ok(()) => {
                let previous = std::mem::replace(&mut self.project, updated);
                self.update_repair_ids();
                self.revision += 1;
                self.restore_review();
                self.preview_cache.invalidate();
                self.inline_editor = None;
                self.status = if kind == "batch" {
                    "已套用批次修改"
                } else if repair_target.is_some() && self.repair_ready() {
                    "字幕已補齊，可以繼續審校"
                } else if kind == "edit" {
                    "已更新譯文"
                } else {
                    "已更新設定"
                }
                .into();
                if kind == "edit" && self.final_review.is_some() {
                    self.pass_edited_cue(cx);
                }
                self.record_change(
                    &previous,
                    match kind {
                        "edit" => "修改譯文",
                        "batch" => "批次取代",
                        "edit_names" | "confirm_names" | "confirm_glossary" => "修改字庫",
                        _ => "修改設定",
                    },
                );
                if kind == "edit_names" {
                    self.preview_edited_names(cx);
                }
                if kind == "confirm_glossary" {
                    self.action("glossary", cx);
                }
                if kind == "confirm_names" {
                    self.start(false, cx);
                }
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    eprintln!("SMOKE_INLINE_SAVED {kind}");
                }
            }
            Err(error) => self.status = error,
        }
        cx.notify();
    }

    pub fn editor_page(&self, cx: &mut Context<Self>) -> Div {
        let editor = self.inline_editor.as_ref().unwrap();
        if let Some(guide) = &editor.background {
            return self.film_editor_page(editor, guide, cx);
        }
        let final_edit = editor.kind == "edit" && self.final_review.is_some();
        let title = match editor.kind {
            "edit" => "編輯這句譯文",
            "final_reason" => "填寫這項例外的理由",
            "batch" => "批次取代",
            "settings" => "模型設定",
            "advanced" => "進階設定",
            "edit_names" => "編輯字庫",
            "confirm_names" | "confirm_glossary" => "確認不確定的名詞",
            "glossary_details" => "待確認的名字",
            _ => "設定模型",
        };
        let preview = editor.preview.as_ref();
        let label = if editor.kind == "glossary_details" {
            "完成".into()
        } else if editor.kind == "edit" && self.final_review.is_some() {
            "儲存並確認".into()
        } else if editor.kind == "confirm_names" {
            "採用並繼續翻譯".into()
        } else if editor.kind == "confirm_glossary" {
            "採用並核對".into()
        } else if let Some(changes) = preview {
            format!("套用 {} 處", changes.len())
        } else if editor.kind == "batch" {
            "預覽修改".into()
        } else {
            "儲存".into()
        };
        div()
            .size_full()
            .when(editor.tuning_open, |page| page.track_focus(&self.focus))
            .bg(rgb(0xfff8ef))
            .text_color(rgb(0x49372d))
            .font_family(UI_FONT)
            .p_6()
            .flex()
            .flex_col()
            .gap_3()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    if this.inline_editor.as_ref().is_some_and(|editor| editor.composing(cx)) { return; }
                    this.inline_editor = None;
                    cx.notify();
                } else if ev.keystroke.key == "enter" && ev.keystroke.modifiers.control {
                    this.save_editor(cx);
                } else if ev.keystroke.key == "tab"
                    && this.inline_editor.as_ref().is_some_and(|editor| editor.kind == "settings")
                {
                    if ev.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id(if editor.tuning_open { "inline_tuning" } else { "inline_content" })
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(820.))
                            .mx_auto()
                            .p_5()
                            .rounded_lg()
                            .bg(rgb(0xfffdf9))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .when(!editor.tuning_open, |d| d
                            .child(
                                div()
                                    .on_mouse_down(gpui::MouseButton::Left, crate::gui_journey::drag_window)
                                    .text_xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(if editor.kind == "edit" && self.final_review.is_some() { format!("修改第 {} 句譯文", self.project.cues[self.selected].id) } else { title.to_string() }),
                            )
                            .child(div().text_sm().child(format!(
                                    "目前檔案：{}",
                                    self.file_title
                                        .trim_start_matches("已開啟 ")
                                        .trim_start_matches("已開啟：")
                                )))
                            )
                            .when(
                                editor.kind == "edit"
                                    || (editor.kind == "batch" && preview.is_none()),
                                |d| {
                                    d.children(
                                        self.project
                                            .cues
                                            .iter()
                                            .enumerate()
                                            .filter(|(i, _)| i.abs_diff(self.selected) <= 1)
                                            .map(|(i, c)| {
                                                div()
                                                    .p_2()
                                                    .rounded_md()
                                                    .bg(rgb(if i == self.selected {
                                                        0xffe7cd
                                                    } else {
                                                        0xf8f1e9
                                                    }))
                                                    .text_sm()
                                                    .child(format!(
                                                        "{} #{}",
                                                        if i == self.selected {
                                                            "目前這句"
                                                        } else if i < self.selected {
                                                            "前一句"
                                                        } else {
                                                            "後一句"
                                                        },
                                                        c.id
                                                    ))
                                                    .child(
                                                        div()
                                                            .child(format!("原文：{}", c.original)),
                                                    )
                                                    .child(
                                                        div().child(format!(
                                                            "譯文：{}",
                                                            c.translation
                                                        )),
                                                    )
                                            }),
                                    )
                                },
                            )
                            .when(editor.kind == "batch" && preview.is_none(), |d| {
                                d.child("尋找文字")
                            })
                            .when(editor.kind == "edit", |d| d.child(if self.final_review.is_some() { self.question_edit_label() } else { "譯文".into() }))
                            .when_some((editor.kind == "edit").then(|| {
                                self.project.cues.get(self.selected)
                                    .and_then(|cue| {
                                        initial_draft(&self.project, cue, || {
                                            self.project.v11.draft.iter().find(|draft| draft.id == cue.id)
                                        })
                                        .filter(|draft| *draft != cue.translation)
                                        .map(str::to_owned)
                                    })
                            }).flatten(), |body, draft| {
                                let field = editor.first.clone();
                                body.child(div().id("restore_initial_draft").text_sm().text_color(rgb(0xad452a))
                                    .cursor_pointer().child("載入 AI 初譯").on_click(cx.listener(move |_, _, window, cx| {
                                        field.update(cx, |input, cx| {
                                            if !input.composing() {
                                                input.set_value(&draft, window, cx);
                                            }
                                        });
                                    })))
                            })
                            .when(editor.kind == "settings" && !editor.tuning_open, |d| d.child(self.settings_help("endpoint", "服務網址", "填模型服務提供的網址，例如 http://127.0.0.1:8080。填好後會自動查詢可用模型。", cx)))
                            .when(preview.is_none() && !editor.tuning_open, |d| {
                                d.child(editor.first.clone()).when_some(
                                    editor.second.clone(),
                                    |d, input| {
                                        d.child(if editor.kind == "settings" {
                                            self.settings_help("model_name", "模型名稱", "從下方清單選擇，或手動輸入服務顯示的完整名稱，例如 qwen2.5:7b。", cx).into_any_element()
                                        } else if editor.kind == "batch" {
                                            div().child("取代為").into_any_element()
                                        } else {
                                            div().child("模型名稱").into_any_element()
                                        })
                                        .child(input)
                                    },
                                )
                            })
                            .when_some(editor.model_picker.as_ref(), |d, picker| {
                                if editor.tuning_open {
                                    d.child(self.model_controls(cx))
                                } else {
                                    d.child(self.model_list(editor, picker, cx))
                                }
                            })
                            .when_some(preview, |d, changes| {
                                d.child(
                                    div()
                                        .id("batch_preview")
                                        .flex_1()
                                        .overflow_y_scroll()
                                        .children(changes.iter().map(|(id, _, new, old)| {
                                            div()
                                                .mb_3()
                                                .p_3()
                                                .rounded_md()
                                                .bg(rgb(0xf8f1e9))
                                                .flex()
                                                .flex_col()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .child(format!("字幕 #{id}")),
                                                )
                                                .child(div().text_sm().child("修改前"))
                                                .child(div().child(old.clone()))
                                                .child(div().text_sm().child("修改後"))
                                                .child(div().child(if new.is_empty() {
                                                    "（空白）".to_string()
                                                } else {
                                                    new.clone()
                                                }))
                                        })),
                                )
                            })
                            .when(!final_edit && !self.status.is_empty(), |d| {
                                d.child(div().text_sm().child(self.status.clone()))
                            }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(820.))
                    .mx_auto()
                    .flex_shrink_0()
                    .p_5()
                    .rounded_lg()
                    .bg(rgb(0xfffdf9))
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .id("inline_save")
                            .when(editor.kind == "settings", |button| button.tab_index(0))
                            .cursor_pointer()
                            .p_3()
                            .rounded_md()
                            .bg(rgb(0xad452a))
                            .text_color(rgb(0xffffff))
                            .child(format!("{label}（Ctrl+Enter）"))
                            .on_click(cx.listener(|this, _, _, cx| this.save_editor(cx))),
                    )
                    .child(
                        div()
                            .id("inline_cancel")
                            .when(editor.kind == "settings", |button| button.tab_index(0))
                            .cursor_pointer()
                            .p_3()
                            .rounded_md()
                            .bg(rgb(0xf4e6d5))
                            .child("取消（Esc）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inline_editor = None;
                                cx.notify();
                            })),
                    )
                    .when(editor.kind == "settings", |bar| bar
                        .child(div().flex_1())
                        .child(div().id("inline_model_controls").tab_index(0)
                            .cursor_pointer().p_3().rounded_md().bg(rgb(0xf4e6d5))
                            .child(if editor.tuning_open { "返回網址與模型" } else { "思考與取樣參數" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(editor) = &mut this.inline_editor {
                                    editor.tuning_open = !editor.tuning_open;
                                    editor.needs_focus = !editor.tuning_open;
                                    if editor.tuning_open {
                                        window.focus(&this.focus, cx);
                                    }
                                    #[cfg(test)]
                                    if smoke_endpoint().is_some() {
                                        eprintln!("SMOKE_TUNING_OPEN {}", editor.tuning_open);
                                    }
                                    cx.notify();
                                }
                            }))))
                    .when(final_edit && !self.status.is_empty(), |d| {
                        d.child(div().flex_1().min_w_0().text_sm().text_color(rgb(0xad452a)).child(self.status.clone()))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use subtitle_crew::model::Cue;

    #[test]
    fn batch_skips_locked_and_rejects_stale_without_partial_changes() {
        let project = Project {
            cues: vec![
                Cue {
                    id: 1,
                    translation: "舊名字".into(),
                    ..Default::default()
                },
                Cue {
                    id: 2,
                    translation: "舊名字".into(),
                    locked: true,
                    ..Default::default()
                },
                Cue {
                    id: 3,
                    translation: "舊名字".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(batch_preview(&project, "", "新").is_err());
        assert!(batch_preview(&project, "不存在", "新").is_err());
        let changes = batch_preview(&project, "舊", "新").unwrap();
        assert_eq!(changes.len(), 2);
        let updated = apply_batch(&project, &changes).unwrap();
        assert_eq!(updated.cues[0].translation, "新名字");
        assert_eq!(updated.cues[1].translation, "舊名字");
        let mut stale = project.clone();
        stale.cues[2].version += 1;
        assert!(apply_batch(&stale, &changes).is_err());
        assert_eq!(stale.cues[0].translation, "舊名字");
    }
}
