use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use gpui::{
    div, img, prelude::*, relative, Animation, AnimationExt, Div, Image, ImageFormat, ObjectFit,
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
}
