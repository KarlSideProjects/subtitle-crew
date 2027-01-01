use super::*;
use gui_studio::WorkflowState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dial {
    Running,
    Paused,
    Finished,
}

impl TranslationTime {
    fn dial(&self, state: WorkflowState) -> Dial {
        if self.started.is_some() {
            Dial::Running
        } else if matches!(
            state,
            WorkflowState::Complete | WorkflowState::NeedsDecision
        ) {
            Dial::Finished
        } else {
            Dial::Paused
        }
    }

    pub(super) fn timer(&self, state: WorkflowState, compact: bool) -> Option<Div> {
        let seconds = self.seconds(Instant::now())?;
        let dial = self.dial(state);
        let (ink, tint) = match dial {
            Dial::Running => (0xa63e23, 0xffe7d6),
            Dial::Paused => (0x875311, 0xffedc5),
            Dial::Finished => (0x126250, 0xdff3e9),
        };
        let height = if compact { 20. } else { 26. };
        let mut timer = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(if compact { 3. } else { 4. }))
            .text_color(rgb(ink))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(dial.icon(seconds, ink, if compact { 21. } else { 26. }))
            .child(
                div()
                    .text_size(px(if compact { 12. } else { 14. }))
                    .child(if compact {
                        "總耗時"
                    } else {
                        "翻譯總耗時"
                    }),
            );
        for (i, value) in Self::parts(seconds).into_iter().enumerate() {
            if i != 0 {
                timer = timer.child(div().text_sm().child(":"));
            }
            timer = timer.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(if compact { 22. } else { 30. }))
                    .h(px(height))
                    .rounded_md()
                    .bg(rgb(tint))
                    .text_size(px(if compact { 13. } else { 16. }))
                    .child(format!("{value:02}")),
            );
        }
        Some(timer.when(!compact, |t| {
            t.child(div().text_xs().text_color(rgb(0x6b584e)).child("本次開檔"))
        }))
    }
}

impl Dial {
    fn icon(self, seconds: u64, ink: u32, size: f32) -> Div {
        div()
            .relative()
            .size(px(size))
            .rounded_full()
            .bg(rgb(ink))
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let center = bounds.center();
                        let at = |x: f32, y: f32| center + gpui::point(px(x * size), px(y * size));
                        let mut path = gpui::PathBuilder::stroke(px(size * 0.105));
                        match self {
                            Self::Running => {
                                let angle = (seconds % 60) as f32 * std::f32::consts::TAU / 60.;
                                for (x, y) in [(1., 0.), (0., 1.), (-1., 0.), (0., -1.)] {
                                    path.move_to(at(x * 0.36, y * 0.36));
                                    path.line_to(at(x * 0.43, y * 0.43));
                                }
                                path.move_to(center);
                                path.line_to(at(0.31 * angle.sin(), -0.31 * angle.cos()));
                            }
                            Self::Paused => {
                                for x in [-0.12, 0.12] {
                                    path.move_to(at(x, -0.22));
                                    path.line_to(at(x, 0.22));
                                }
                            }
                            Self::Finished => {
                                path.move_to(at(-0.25, 0.));
                                path.line_to(at(-0.065, 0.18));
                                path.line_to(at(0.26, -0.18));
                            }
                        }
                        if let Ok(path) = path.build() {
                            window.paint_path(path, rgb(0xffffff));
                        }
                    },
                )
                .size_full(),
            )
            .when(self == Self::Running, |face| {
                face.flex().items_center().justify_center().child(
                    div()
                        .absolute()
                        .size(px(4.))
                        .rounded_full()
                        .bg(rgb(0xffffff)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dial_tracks_the_translation_clock_not_the_review_job() {
        let mut time = TranslationTime::default();
        let now = Instant::now();
        assert!(time.timer(WorkflowState::Ready, true).is_none());
        time.start(now);
        assert_eq!(time.dial(WorkflowState::Reviewing), Dial::Running);
        time.stop(now);
        for state in [
            WorkflowState::Cancelled,
            WorkflowState::Blocked,
            WorkflowState::Repairing,
            WorkflowState::Reviewing,
        ] {
            assert_eq!(time.dial(state), Dial::Paused);
        }
        assert_eq!(time.dial(WorkflowState::Complete), Dial::Finished);
        assert_eq!(time.dial(WorkflowState::NeedsDecision), Dial::Finished);
        assert_eq!(TranslationTime::parts(360_061), [100, 1, 1]);
    }
}
