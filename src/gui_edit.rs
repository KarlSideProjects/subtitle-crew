use super::*;

type BatchChange = (usize, u64, String, String);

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
        Ok(updated)
    } else {
        Err("字幕已保留、資料過期或版本已達上限".into())
    }
}

pub struct Editor {
    kind: &'static str,
    pub first: gpui::Entity<gui_input::TextInput>,
    second: Option<gpui::Entity<gui_input::TextInput>>,
    revision: u64,
    preview: Option<Vec<BatchChange>>,
    pub needs_focus: bool,
}

impl Studio {
    pub fn open_editor(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        let (first, second, multiline) = match kind {
            "edit" => match self.project.cues.get(self.selected) {
                Some(cue) if !cue.locked => (cue.translation.clone(), None, true),
                _ => {
                    self.status = "這句已保留或不存在".into();
                    cx.notify();
                    return;
                }
            },
            "film_input" => (String::new(), Some(String::new()), false),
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
        let first = cx.new(|cx| gui_input::TextInput::new(first, multiline, cx));
        let second = second
            .map(|value| cx.new(|cx| gui_input::TextInput::new(value, kind == "film_input", cx)));
        self.status.clear();
        self.inline_editor = Some(Editor {
            kind,
            first,
            second,
            revision: self.revision,
            preview: None,
            needs_focus: true,
        });
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_INLINE {kind}");
        }
        cx.notify();
    }

    fn save_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.inline_editor.as_ref() else {
            return;
        };
        if editor.revision != self.revision || self.cancel.is_some() || self.starting {
            self.status = "資料已變更，請重新開啟表單".into();
            cx.notify();
            return;
        }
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
        if kind == "film_input" {
            self.inline_editor = None;
            self.start_film(first, second, cx);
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
        let result: Result<(), String> = match kind {
            "edit" => {
                let cue = updated.cues[self.selected].clone();
                if engine::apply_translation(&mut updated, cue.id, cue.version, first) {
                    Ok(())
                } else {
                    Err("字幕已保留或資料過期".into())
                }
            }
            "batch" => apply_batch(&updated, editor.preview.as_ref().unwrap()).map(|next| {
                updated = next;
            }),
            "edit_names" => gui_glossary::apply_names(&mut updated, &first),
            "confirm_names" | "confirm_glossary" => gui_glossary::apply_rows(&mut updated, &first),
            "settings" => {
                updated.settings.endpoint = first;
                updated.settings.model = second;
                Ok(())
            }
            "advanced" => serde_json::from_str::<subtitle_crew::model::AdvancedSettings>(&first)
                .map_err(|e| e.to_string())
                .and_then(|advanced| {
                    advanced.tuning.validate()?;
                    apply_advanced_preset(&mut updated, advanced);
                    Ok(())
                }),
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
        };
        match result {
            Ok(()) => {
                self.undo = Some(self.project.clone());
                self.project = updated;
                self.revision += 1;
                self.restore_review();
                self.preview_cache.invalidate();
                self.inline_editor = None;
                self.status = if kind == "batch" {
                    "已套用批次修改"
                } else if kind == "edit" {
                    "已更新譯文"
                } else {
                    "已更新設定"
                }
                .into();
                self.inline_undo = matches!(kind, "edit" | "batch").then_some(self.revision);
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

    pub fn undo_notice(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .gap_2()
            .child(
                div()
                    .id("inline_undo")
                    .cursor_pointer()
                    .px_2()
                    .bg(rgb(0xf4e6d5))
                    .child("復原上次變更")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.inline_undo == Some(this.revision)
                            && this.cancel.is_none()
                            && !this.starting
                        {
                            if let Some(project) = this.undo.take() {
                                this.project = project;
                                this.preview_cache.invalidate();
                                this.restore_review();
                                this.revision += 1;
                                this.status = "已復原".into();
                            }
                        }
                        this.inline_undo = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("inline_dismiss")
                    .cursor_pointer()
                    .px_2()
                    .child("關閉")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inline_undo = None;
                        cx.notify();
                    })),
            )
    }

    pub fn editor_page(&self, cx: &mut Context<Self>) -> Div {
        let editor = self.inline_editor.as_ref().unwrap();
        let title = match editor.kind {
            "edit" => "編輯這句譯文",
            "batch" => "批次取代",
            "settings" => "模型設定",
            "advanced" => "進階設定",
            "edit_names" => "編輯字庫",
            "confirm_names" | "confirm_glossary" => "確認不確定的名詞",
            "film_input" => "提供片名或劇情介紹",
            "glossary_details" => "待確認的名字",
            _ => "設定模型",
        };
        let preview = editor.preview.as_ref();
        let label = if editor.kind == "glossary_details" {
            "完成".into()
        } else if editor.kind == "confirm_names" {
            "採用並繼續翻譯".into()
        } else if editor.kind == "confirm_glossary" {
            "採用並核對".into()
        } else if editor.kind == "film_input" {
            "提供劇情或上網查詢".into()
        } else if let Some(changes) = preview {
            format!("套用 {} 處", changes.len())
        } else if editor.kind == "batch" {
            "預覽修改".into()
        } else {
            "儲存".into()
        };
        div()
            .size_full()
            .bg(rgb(0xfff8ef))
            .text_color(rgb(0x49372d))
            .font_family("Noto Sans CJK TC")
            .p_6()
            .flex()
            .flex_col()
            .gap_3()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.inline_editor = None;
                    cx.notify();
                } else if ev.keystroke.key == "enter" && ev.keystroke.modifiers.control {
                    this.save_editor(cx);
                }
            }))
            .child(
                div()
                    .id("inline_content")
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
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(title),
                            )
                            .child(div().text_sm().child(format!(
                                    "目前檔案：{}",
                                    self.file_title
                                        .trim_start_matches("已開啟 ")
                                        .trim_start_matches("已開啟：")
                                )))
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
                            .when(editor.kind == "film_input", |d| {
                                d.child("片名或影片連結（選填）")
                                    .child(div().text_sm().child("填寫劇情介紹時不會查詢網站。"))
                            })
                            .when(editor.kind == "batch" && preview.is_none(), |d| {
                                d.child("尋找文字")
                            })
                            .when(editor.kind == "edit", |d| d.child("譯文"))
                            .when(editor.kind == "settings", |d| d.child("服務網址"))
                            .when(preview.is_none(), |d| {
                                d.child(editor.first.clone()).when_some(
                                    editor.second.clone(),
                                    |d, input| {
                                        d.child(if editor.kind == "batch" {
                                            "取代為"
                                        } else if editor.kind == "film_input" {
                                            "劇情介紹（選填，最多 1500 字）"
                                        } else {
                                            "模型名稱"
                                        })
                                        .child(input)
                                    },
                                )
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
                            .when(!self.status.is_empty(), |d| {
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
                            .cursor_pointer()
                            .p_3()
                            .rounded_md()
                            .bg(rgb(0xf4e6d5))
                            .child("取消（Esc）")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inline_editor = None;
                                cx.notify();
                            })),
                    ),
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
