use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use gpui::{
    div, img, prelude::*, px, relative, Animation, AnimationExt, Div, Image, ImageFormat,
    ObjectFit, Pixels,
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

pub(super) fn cat_scene(step: usize, running: bool) -> Div {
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
        .w_full()
        .h_full()
        .overflow_hidden()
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

const STATION_ROWS: [usize; 7] = [0, 2, 3, 4, 1, 5, 6];
const STATION_FRAMES: usize = 36;
pub(super) const STATION_DURATION: Duration = Duration::from_millis(2400);

fn station_frame(progress: f32) -> usize {
    ((progress * STATION_FRAMES as f32).round() as usize).min(STATION_FRAMES - 1)
}

pub(super) fn station_character(
    station: usize,
    size: Pixels,
    running: bool,
    preview: Option<u64>,
) -> Div {
    static SHEET: OnceLock<Arc<Image>> = OnceLock::new();
    let sheet = SHEET.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/crew/stations.png").to_vec(),
        ))
    });
    let frame = img(sheet.clone())
        .absolute()
        .left(px(0.))
        .top(relative(-(STATION_ROWS[station] as f32)))
        .w(relative(STATION_FRAMES as f32))
        .h(relative(STATION_ROWS.len() as f32))
        .object_fit(ObjectFit::Fill);
    let slot = div().relative().size(size).overflow_hidden();
    let animation = Animation::new(STATION_DURATION).with_steps(STATION_FRAMES);
    if running {
        slot.child(
            frame.with_animation("station_work", animation.repeat(), |frame, progress| {
                frame.left(relative(-(station_frame(progress) as f32)))
            }),
        )
    } else if let Some(preview) = preview {
        slot.child(frame.with_animation(
            ("station_preview", preview),
            animation,
            |frame, progress| frame.left(relative(-(station_frame(progress) as f32))),
        ))
    } else {
        slot.child(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_positions_skip_padding_and_cover_the_sheet() {
        assert_eq!(frame_position(0), (-2. / 600., -2. / 400.));
        assert_eq!(frame_position(5), (-3022. / 600., -2. / 400.));
        assert_eq!(frame_position(6), (-2. / 600., -406. / 400.));
        assert_eq!(frame_position(35), (-3022. / 600., -2022. / 400.));
    }

    #[test]
    fn station_atlas_covers_each_character_and_frame() {
        let sheet = image::load_from_memory(include_bytes!("../assets/crew/stations.png"))
            .unwrap()
            .into_rgba8();
        assert_eq!(sheet.dimensions(), (36 * 96, 7 * 96));
        let mut rows = STATION_ROWS;
        rows.sort_unstable();
        assert_eq!(rows, [0, 1, 2, 3, 4, 5, 6]);
        for index in 0..STATION_FRAMES {
            assert_eq!(station_frame(index as f32 / STATION_FRAMES as f32), index);
        }
        assert_eq!(station_frame(1.), 35);
    }
}
