use std::io;

use resvg::usvg::{Options, Resolvers, Tree};
use tiny_skia::{Pixmap, Transform};

use crate::common::{
    button::{BACK, HOME, POWER},
    screen::{
        errands::Errand,
        picture::Picture,
        toolbar::{Item, Tool},
    },
};

const SIZE: u32 = 192;
const ICON_ROW: f64 = 148.0;

const TOOLS: [(Tool, &str); 6] = [
    (
        Tool::Button(BACK),
        include_str!("../../icons/android/arrow_back.svg"),
    ),
    (
        Tool::Button(HOME),
        include_str!("../../icons/android/home.svg"),
    ),
    (
        Tool::Button(POWER),
        include_str!("../../icons/android/lock.svg"),
    ),
    (
        Tool::Errand(Errand::Screenshot),
        include_str!("../../icons/android/photo_camera.svg"),
    ),
    (
        Tool::Errand(Errand::Rotation),
        include_str!("../../icons/android/screen_rotation.svg"),
    ),
    (
        Tool::Errand(Errand::Appearance),
        include_str!("../../icons/android/contrast.svg"),
    ),
];

pub fn tools() -> io::Result<Vec<Item>> {
    let items = TOOLS.iter().map(|&(tool, svg)| {
        Ok(Item {
            tool,
            icon: draw(svg)?,
            icon_row: ICON_ROW,
        })
    });

    items.collect()
}

fn draw(svg: &str) -> io::Result<Picture> {
    let tree = Tree::from_str(svg, &Options::default(), &Resolvers::default())
        .map_err(io::Error::other)?;
    let scale = SIZE as f32 / tree.size().width().max(tree.size().height());

    let mut pixels = Pixmap::new(SIZE, SIZE).expect("a small square");
    let scale = Transform::from_scale(scale, scale);
    resvg::render(&tree, scale, &mut pixels.as_mut());

    Ok(Picture {
        size: (SIZE as usize, SIZE as usize),
        colors: pixels.take(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_draws_something() {
        for item in tools().unwrap() {
            let pixels = item.icon.colors.as_chunks::<4>().0;

            assert!(pixels.iter().any(|pixel| pixel[3] == u8::MAX));
            assert!(pixels.iter().any(|pixel| pixel[3] == 0));
        }
    }
}
