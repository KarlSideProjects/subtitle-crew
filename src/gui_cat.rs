use std::{
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use gpui::{
    div, img, prelude::*, px, relative, rgb, Animation, AnimationExt, Div, FontWeight, Image,
    ImageFormat, ObjectFit, Pixels,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CatStage {
    Reading,
    Glossary,
    Translating,
    Reviewing,
    Editing,
    Verifying,
}

fn sprite(step: usize) -> Arc<Image> {
    static SPRITES: [OnceLock<Arc<Image>>; 7] = [const { OnceLock::new() }; 7];
    let bytes: &[u8] = match step {
        0 => include_bytes!("../assets/crew/1.png"),
        1 => include_bytes!("../assets/crew/2.png"),
        2 => include_bytes!("../assets/crew/3.png"),
        3 => include_bytes!("../assets/crew/4.png"),
        4 => include_bytes!("../assets/crew/5.png"),
        5 => include_bytes!("../assets/crew/6.png"),
        6 => include_bytes!("../assets/crew/7.png"),
        _ => unreachable!("invalid journey step"),
    };
    SPRITES[step]
        .get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
        .clone()
}

fn frame_position(index: usize) -> (f32, f32) {
    (
        -(((index % 6) * 604 + 2) as f32) / 600.,
        -(((index / 6) * 404 + 2) as f32) / 400.,
    )
}

pub(super) fn cat_scene(step: usize, running: bool, width: f32) -> Div {
    static STARTS: OnceLock<Arc<Image>> = OnceLock::new();
    let starts = STARTS.get_or_init(|| {
        let bytes = include_bytes!("../assets/crew/scene-starts.png");
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
    });
    let make_sheet = || {
        let (left, top) = frame_position(0);
        img(sprite(step))
            .absolute()
            .left(relative(left))
            .top(relative(top))
            .w(relative(604. * 6. / 600.))
            .h(relative(404. * 6. / 400.))
            .object_fit(ObjectFit::Fill)
    };
    div()
        .relative()
        .w(px(width))
        .h(px(width * 2. / 3.))
        .flex_shrink_0()
        .overflow_hidden()
        // Keep the current highlight visible while GPUI decodes a new opaque sheet.
        .child(
            img(starts.clone())
                .absolute()
                .left(relative(-2. / 600.))
                .top(relative(-((step * 404 + 2) as f32) / 400.))
                .w(relative(604. / 600.))
                .h(relative(404. * 7. / 400.))
                .object_fit(ObjectFit::Fill),
        )
        .when(running, |container| {
            let animation = Animation::new(Duration::from_millis(2400));
            let animation = if step == 6 {
                animation
            } else {
                animation.repeat()
            };
            container.child(make_sheet().with_animation(
                ("crew-motion", step),
                animation,
                |frame, progress| {
                    let index = ((progress * 36.) as usize).min(35);
                    let (left, top) = frame_position(index);
                    frame.left(relative(left)).top(relative(top))
                },
            ))
        })
        .when(!running, |container| container.child(make_sheet()))
}

const STATIONS: [&[u8]; 7] = [
    include_bytes!("../assets/crew/pelican.png"),
    include_bytes!("../assets/crew/crab.png"),
    include_bytes!("../assets/crew/cat.png"),
    include_bytes!("../assets/crew/owl.png"),
    include_bytes!("../assets/crew/hedgehog.png"),
    include_bytes!("../assets/crew/squirrel.png"),
    include_bytes!("../assets/crew/firefly.png"),
];
const STATION_ICONS: [&[u8]; 7] = [
    include_bytes!("../assets/crew/pelican-small.png"),
    include_bytes!("../assets/crew/crab-small.png"),
    include_bytes!("../assets/crew/cat-small.png"),
    include_bytes!("../assets/crew/owl-small.png"),
    include_bytes!("../assets/crew/hedgehog-small.png"),
    include_bytes!("../assets/crew/squirrel-small.png"),
    include_bytes!("../assets/crew/firefly-small.png"),
];
const ICON_SIZE: u32 = 37;
const STATION_FRAMES: usize = 36;
const STATION_COLUMNS: usize = STATION_FRAMES / 2;

fn card_frame_size(station: usize) -> u32 {
    if station == 2 {
        168
    } else {
        144
    }
}

// Two rows per action keep the full-resolution atlas below 4096 pixels.
fn station_cell(action: Action, index: usize) -> (usize, usize) {
    (
        index % STATION_COLUMNS,
        action as usize * 2 + index / STATION_COLUMNS,
    )
}

pub(super) const STATION_DURATION: Duration = Duration::from_millis(2400);

// Action order in each character's sheet, shared with render.html.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Idle,
    Start,
    Work,
    Wait,
    Retry,
    Done,
    Error,
}

pub(super) const ACTIONS: [(Action, &str); 7] = [
    (Action::Idle, "待機"),
    (Action::Start, "開始"),
    (Action::Work, "工作"),
    (Action::Wait, "等待"),
    (Action::Retry, "重試"),
    (Action::Done, "完成"),
    (Action::Error, "錯誤"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Motion {
    Still,
    Frozen(Action),
    Live(Action, usize),
    Preview(Action, u64),
}

fn station_frame(progress: f32) -> usize {
    ((progress * STATION_FRAMES as f32).round() as usize).min(STATION_FRAMES - 1)
}

pub(super) fn station_character(station: usize, size: Pixels, motion: Motion) -> Div {
    static SHEETS: [OnceLock<Arc<Image>>; 7] = [const { OnceLock::new() }; 7];
    static ICONS: [OnceLock<Arc<Image>>; 7] = [const { OnceLock::new() }; 7];
    let (cache, bytes) = if size == px(ICON_SIZE as f32) {
        (&ICONS[station], STATION_ICONS[station])
    } else {
        (&SHEETS[station], STATIONS[station])
    };
    let sheet = cache.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())));
    let frame = img(sheet.clone())
        .absolute()
        .left(px(0.))
        .top(px(0.))
        .w(relative(STATION_COLUMNS as f32))
        .h(relative((2 * ACTIONS.len()) as f32))
        .object_fit(ObjectFit::Fill);
    let slot = div()
        .relative()
        .size(size)
        .flex_shrink_0()
        .overflow_hidden();
    let clip = || Animation::new(STATION_DURATION).with_steps(STATION_FRAMES);
    let (action, id, clips) = match motion {
        Motion::Still => return slot.child(frame),
        Motion::Frozen(action) => {
            let (x, y) = station_cell(action, STATION_FRAMES - 1);
            return slot.child(frame.top(relative(-(y as f32))).left(relative(-(x as f32))));
        }
        Motion::Preview(action, sequence) => (action, ("station_preview", sequence), vec![clip()]),
        Motion::Live(action, sequence) => {
            let clips = match action {
                Action::Start | Action::Retry => vec![clip(), clip().repeat()],
                Action::Work | Action::Wait => vec![clip().repeat()],
                Action::Idle | Action::Done | Action::Error => vec![clip()],
            };
            let id = (sequence * STATIONS.len() + station) * ACTIONS.len() + action as usize;
            (action, ("station_live", id as u64), clips)
        }
    };
    slot.child(
        frame.with_animations(id, clips, move |frame, index, progress| {
            let action = if index == 0 { action } else { Action::Work };
            let (x, y) = station_cell(action, station_frame(progress));
            frame.top(relative(-(y as f32))).left(relative(-(x as f32)))
        }),
    )
}

pub(super) fn progress_card(
    station: usize,
    motion: Motion,
    heading: String,
    detail: String,
    fraction: Option<f32>,
    current: String,
    next: String,
) -> Div {
    let stage_width = 174.;
    let character_size = card_frame_size(station) as f32;
    let border = rgb(0xead9c8);
    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded_xl()
        .border_1()
        .border_color(border)
        .bg(rgb(0xfffdf9))
        .text_color(rgb(0x432d26))
        .child(
            div()
                .flex()
                .min_h(px(144.))
                .child(
                    div()
                        .id("crew-feature")
                        .relative()
                        .w(px(stage_width))
                        .flex_shrink_0()
                        .bg(rgb(0xfff0dd))
                        .child(
                            div()
                                .absolute()
                                .top(px(135.))
                                .left(px((stage_width - 84.) / 2.))
                                .w(px(84.))
                                .h(px(7.))
                                .rounded_full()
                                .bg(rgb(0xf1dbc3)),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px((stage_width - character_size) / 2.))
                                .top(px(0.))
                                .child(station_character(station, px(character_size), motion)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(heading),
                        )
                        .child(div().text_sm().text_color(rgb(0x6b594d)).child(detail))
                        .children(fraction.filter(|value| value.is_finite()).map(|value| {
                            let progress = value.clamp(0., 1.);
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(6.))
                                        .overflow_hidden()
                                        .rounded_full()
                                        .bg(rgb(0xead9c8))
                                        .child(
                                            div()
                                                .w(relative(progress))
                                                .h_full()
                                                .rounded_full()
                                                .bg(rgb(0x21735d)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(0x145d48))
                                        .child(format!("{}%", (progress * 100.).floor() as usize)),
                                )
                        })),
                ),
        )
        .child(
            div()
                .min_h(px(40.))
                .border_t_1()
                .border_color(border)
                .px_4()
                .py_2()
                .flex()
                .items_center()
                .gap_3()
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0x145d48))
                        .child(current),
                )
                .child(div().flex_1().min_w_0().flex().justify_end().child(next)),
        )
}

const HANDOFF_HOP: Duration = Duration::from_millis(500);
const HANDOFF_PAUSE: Duration = Duration::from_millis(110);

fn handoff_duration(via: Option<usize>) -> Duration {
    if via.is_some() {
        HANDOFF_HOP * 2 + HANDOFF_PAUSE
    } else {
        HANDOFF_HOP
    }
}

pub(super) fn station_center(station: usize) -> f32 {
    (station as f32 + 0.5) / STATIONS.len() as f32
}

fn relay_ticket_position(
    from: usize,
    to: usize,
    via: Option<usize>,
    elapsed: Duration,
) -> Option<(f32, f32, f32)> {
    let duration = handoff_duration(via);
    if from == to || from >= STATIONS.len() || to >= STATIONS.len() || elapsed >= duration {
        return None;
    }
    let opacity = (elapsed.min(duration - elapsed).as_secs_f32() * 14.).min(1.);
    let (from, to, within_hop) = match via {
        Some(via) if elapsed < HANDOFF_HOP => (from, via, elapsed),
        Some(via) if elapsed < HANDOFF_HOP + HANDOFF_PAUSE => {
            return Some((station_center(via), 1., opacity));
        }
        Some(via) => (via, to, elapsed - HANDOFF_HOP - HANDOFF_PAUSE),
        None => (from, to, elapsed),
    };
    let t = within_hop.as_secs_f32() / HANDOFF_HOP.as_secs_f32();
    let easing = t * t * (3. - 2. * t);
    let arc = (std::f32::consts::PI * easing).sin();
    let x = station_center(from) + (station_center(to) - station_center(from)) * easing;
    Some((x, 1. - 9. * arc, opacity))
}

fn number_bounces(motion: Motion) -> bool {
    matches!(
        motion,
        Motion::Live(
            Action::Start | Action::Work | Action::Wait | Action::Retry,
            _
        )
    )
}

pub(super) fn relay_strip(
    titles: [&'static str; 7],
    motions: [Motion; 7],
    live: Option<usize>,
    checked: [bool; 7],
    handoff: Option<(usize, usize, u64, Instant)>,
) -> Div {
    let column = relative(1. / STATIONS.len() as f32);
    div()
        .relative()
        .w_full()
        .h(px(68.))
        .flex_shrink_0()
        .children((0..STATIONS.len() - 1).map(|i| {
            let connected = checked[i] && (checked[i + 1] || live == Some(i + 1));
            div()
                .absolute()
                .left(relative(station_center(i)))
                .top(px(26.))
                .w(column)
                .h(px(3.))
                .bg(rgb(if connected { 0x68b499 } else { 0xead9c8 }))
        }))
        .child(
            div()
                .id("crew-relay-stations")
                .flex()
                .children(titles.into_iter().enumerate().map(|(i, title)| {
                    let active = live == Some(i) && !checked[i];
                    let (ink, border, fill) = if active {
                        (0xad452a, 0xc2633d, 0xffead4)
                    } else if checked[i] {
                        (0x145d48, 0x68b499, 0xeff8f1)
                    } else {
                        (0x6b594d, 0xead9c8, 0xfffdf9)
                    };
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .flex_shrink_0()
                        .w(column)
                        .pt(px(6.))
                        .gap_1()
                        .child(
                            div()
                                .relative()
                                .size(px(43.))
                                .rounded_full()
                                .border_2()
                                .border_color(rgb(border))
                                .bg(rgb(fill))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(station_character(i, px(ICON_SIZE as f32), motions[i])),
                        )
                        .child(
                            div()
                                .text_center()
                                .text_size(px(12.))
                                .line_height(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(ink))
                                .child(title),
                        )
                })),
        )
        .children(handoff.and_then(|(from, to, sequence, started)| {
            let via = (from < 4 && to == 5 && checked[4]).then_some(4);
            relay_ticket_position(from, to, via, started.elapsed())?;
            Some(
                div()
                    .absolute()
                    .child(
                        div()
                            .absolute()
                            .left(px(-11.))
                            .w(px(22.))
                            .h(px(15.))
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(0x8a401b))
                            .bg(rgb(0xfff8cf))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .items_center()
                            .gap(px(2.))
                            .children(
                                [12., 8.]
                                    .map(|width| div().w(px(width)).h(px(1.)).bg(rgb(0xb2502b))),
                            ),
                    )
                    .with_animation(
                        ("crew-relay-ticket", sequence),
                        Animation::new(handoff_duration(via)),
                        move |ticket, frame| {
                            if frame >= 1. {
                                return ticket.opacity(0.);
                            }
                            // Use the real handoff time across page changes.
                            if let Some((x, y, opacity)) =
                                relay_ticket_position(from, to, via, started.elapsed())
                            {
                                ticket.left(relative(x)).top(px(y)).opacity(opacity)
                            } else {
                                ticket.opacity(0.)
                            }
                        },
                    ),
            )
        }))
        // Keep both markers above the sprites and ticket, with the number painted last.
        .children(motions.into_iter().enumerate().map(|(i, motion)| {
            let active = live == Some(i) && !checked[i];
            let color = if active {
                0xad452a
            } else if checked[i] {
                0x176b55
            } else {
                0x71594b
            };
            let number = div()
                .absolute()
                .left(px(-31.))
                .top(px(5.))
                .size(px(20.))
                .border_1()
                .border_color(rgb(0xfffdf9))
                .rounded_full()
                .bg(rgb(color))
                .text_color(rgb(0xffffff))
                .font_weight(FontWeight::BOLD)
                .text_size(px(13.))
                .line_height(px(18.))
                .text_center()
                .child((i + 1).to_string());
            let anchor = div()
                .absolute()
                .left(relative(station_center(i)))
                .top(px(0.))
                .when(checked[i], |anchor| {
                    anchor.child(
                        div()
                            .absolute()
                            .left(px(22.))
                            .top(px(35.))
                            .size(px(15.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(0x93c9b6))
                            .bg(rgb(0xf2fbf6))
                            .text_color(rgb(0x176b55))
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .line_height(px(13.))
                            .text_center()
                            .child("✓"),
                    )
                });
            if active && number_bounces(motion) {
                anchor.child(number.with_animation(
                    ("crew-station-number", i),
                    Animation::new(Duration::from_millis(1200)).repeat(),
                    |badge, t| badge.top(px(2.5 * (1. + (t * std::f32::consts::TAU).cos()))),
                ))
            } else {
                anchor.child(number)
            }
        }))
}

// Render production cards without waiting for a translation or a model.
#[cfg(test)]
pub(super) fn crew_smoke() -> Div {
    div()
        .size_full()
        .bg(rgb(0xffffff))
        .children((0..STATIONS.len()).map(|i| {
            div()
                .absolute()
                .left(px((i % 4 * 240) as f32))
                .top(px((i / 4 * 200) as f32))
                .w(px(240.))
                .child(progress_card(
                    i,
                    Motion::Live(Action::Work, i),
                    String::new(),
                    String::new(),
                    None,
                    format!("第 {} 站", i + 1),
                    String::new(),
                ))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn station_number_moves_only_during_live_work() {
        for (action, _) in ACTIONS {
            assert_eq!(
                number_bounces(Motion::Live(action, 0)),
                !matches!(action, Action::Idle | Action::Done | Action::Error)
            );
            assert!(!number_bounces(Motion::Preview(action, 0)));
            assert!(!number_bounces(Motion::Frozen(action)));
        }
        assert!(!number_bounces(Motion::Still));
    }

    #[test]
    fn frame_positions_skip_padding_and_cover_the_sheet() {
        assert_eq!(frame_position(0), (-2. / 600., -2. / 400.));
        assert_eq!(frame_position(5), (-3022. / 600., -2. / 400.));
        assert_eq!(frame_position(6), (-2. / 600., -406. / 400.));
        assert_eq!(frame_position(35), (-3022. / 600., -2022. / 400.));
    }

    #[test]
    fn relay_ticket_crosses_skipped_stations_and_disappears_on_arrival() {
        assert_eq!(
            relay_ticket_position(0, 6, None, Duration::ZERO),
            Some((station_center(0), 1., 0.))
        );
        let (x, y, alpha) = relay_ticket_position(0, 6, None, HANDOFF_HOP / 2).unwrap();
        assert!((x - station_center(3)).abs() < f32::EPSILON);
        assert_eq!((y, alpha), (-8., 1.));
        assert_eq!(relay_ticket_position(0, 6, None, HANDOFF_HOP), None);
        assert_eq!(relay_ticket_position(6, 6, None, Duration::ZERO), None);
        assert_eq!(relay_ticket_position(6, 7, None, Duration::ZERO), None);
    }

    #[test]
    fn relay_ticket_pauses_at_completed_technical_check() {
        let via = Some(4);
        for elapsed in [HANDOFF_HOP, HANDOFF_HOP + HANDOFF_PAUSE] {
            assert_eq!(
                relay_ticket_position(3, 5, via, elapsed),
                Some((station_center(4), 1., 1.))
            );
        }
        let second_arc = HANDOFF_HOP + HANDOFF_PAUSE + HANDOFF_HOP / 2;
        let (x, y, _) = relay_ticket_position(3, 5, via, second_arc).unwrap();
        assert!(x > station_center(4) && x < station_center(5));
        assert_eq!(y, -8.);
        assert!(handoff_duration(via) <= Duration::from_millis(1200));
        assert_eq!(
            relay_ticket_position(3, 5, via, handoff_duration(via)),
            None
        );
    }

    #[test]
    fn station_atlas_covers_each_character_and_frame() {
        for station in 0..STATIONS.len() {
            for (bytes, size) in [
                (STATIONS[station], card_frame_size(station)),
                (STATION_ICONS[station], ICON_SIZE),
            ] {
                let sheet = image::load_from_memory(bytes).unwrap().into_rgba8();

                let edge = size - 1;
                assert_eq!(sheet.dimensions(), (18 * size, 14 * size));
                let mut rows = std::collections::HashSet::new();
                for (action, _) in ACTIONS {
                    let mut frames = std::collections::HashSet::new();
                    for i in 0..STATION_FRAMES {
                        let (x, y) = station_cell(action, i);
                        assert_eq!(y * 18 + x, action as usize * 36 + i);
                        let frame = image::imageops::crop_imm(
                            &sheet,
                            x as u32 * size,
                            y as u32 * size,
                            size,
                            size,
                        )
                        .to_image();
                        assert!(frame.pixels().any(|p| p[3] == 255));
                        for n in 0..size {
                            for (x, y) in [(n, 0), (n, edge), (0, n), (edge, n)] {
                                assert_eq!(frame.get_pixel(x, y)[3], 0);
                            }
                        }
                        frames.insert(frame.into_raw());
                    }
                    assert!(frames.len() > 1);
                    assert!(rows.insert(
                        image::imageops::crop_imm(
                            &sheet,
                            0,
                            action as u32 * 2 * size,
                            sheet.width(),
                            2 * size
                        )
                        .to_image()
                        .into_raw()
                    ));
                }
            }
        }
        for index in 0..STATION_FRAMES {
            assert_eq!(station_frame(index as f32 / STATION_FRAMES as f32), index);
        }
        assert_eq!(station_frame(1.), 35);
    }
}
