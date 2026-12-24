use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::common::{
    canvas::{Artwork, Rect},
    skin::{Hole, Shell, Skin},
};

#[derive(Debug, PartialEq)]
struct Frame {
    display: (f64, f64),
    corner: f64,

    size: (f64, f64),
    at: (f64, f64),

    back: PathBuf,
    mask: Option<PathBuf>,
}

pub fn skin(display: (u32, u32), frame: Option<&Path>) -> io::Result<Skin> {
    let display = (f64::from(display.0), f64::from(display.1));
    let frame = frame.map(read).transpose()?;

    match frame.filter(|frame| frame.display == display) {
        Some(frame) => framed(&frame),
        None => Ok(Skin::plain(display)),
    }
}

fn framed(frame: &Frame) -> io::Result<Skin> {
    let cover = frame.mask.as_deref().map(Artwork::open_image);

    Ok(Skin {
        shell: Shell::Whole(Artwork::open_image(&frame.back)?),
        buttons: Vec::new(),
        hole: Hole::Rounded {
            corner: frame.corner,
            cover: cover.transpose()?,
        },

        body: Rect {
            x: 0.0,
            y: 0.0,
            width: frame.size.0,
            height: frame.size.1,
        },
        screen: Rect {
            x: frame.at.0,
            y: frame.at.1,
            width: frame.display.0,
            height: frame.display.1,
        },
        size: frame.size,
        scale_max: 1.0,
    })
}

fn read(folder: &Path) -> io::Result<Frame> {
    let path = folder.join("layout");
    let wrong = |reason: &str| {
        io::Error::other(format!(
            "could not read the device frame {}: {reason}",
            path.display()
        ))
    };
    let text = fs::read_to_string(&path).map_err(|err| wrong(&err.to_string()))?;

    parse(&text, folder).ok_or_else(|| wrong("something is missing in it"))
}

fn parse(text: &str, folder: &Path) -> Option<Frame> {
    let values = values(text);
    let find = |start: &str, end: &str| {
        let mut found = values
            .iter()
            .filter(|(name, _)| name.starts_with(start) && name.ends_with(end));

        found.next()
    };
    let number = |start: &str, end: &str| find(start, end)?.1.parse::<f64>().ok();

    let (device, _) = values
        .iter()
        .find(|(name, value)| name.starts_with("layouts.") && value == "device")?;
    let device = device.strip_suffix("name")?;
    let layout = &device[..device.trim_end_matches('.').rfind('.')? + 1];

    Some(Frame {
        display: (
            number("parts.device.display.", ".width")?,
            number("parts.device.display.", ".height")?,
        ),
        corner: number("parts.device.display.", ".corner_radius").unwrap_or(0.0),

        size: (
            number(&format!("{layout}width"), "")?,
            number(&format!("{layout}height"), "")?,
        ),
        at: (
            number(&format!("{device}x"), "")?,
            number(&format!("{device}y"), "")?,
        ),

        back: folder.join(&find("parts.", ".background.image")?.1),
        mask: find("parts.", ".foreground.mask").map(|(_, name)| folder.join(name)),
    })
}

fn values(text: &str) -> Vec<(String, String)> {
    let mut folders: Vec<&str> = Vec::new();
    let mut values = Vec::new();

    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();

        match words.as_slice() {
            [folder, "{"] => folders.push(folder),
            ["}"] => {
                folders.pop();
            }
            [name, value] => {
                let name = [folders.as_slice(), &[name]].concat().join(".");

                values.push((name, value.to_string()));
            }
            _ => {}
        }
    }

    values
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: &str = "\
parts {
  device {
    display {
      width 1280
      height 2856
      x 0
      y 0
      corner_radius 109
    }
  }
  portrait {
    background {
      image back.webp
    }
    foreground {
      mask mask.webp
      cutout hole
    }
  }
}
layouts {
  portrait {
    width 1408
    height 2974
    event EV_SW:0:1
    part1 {
      name portrait
      x 0
      y 0
    }
    part2 {
      name device
      x 60
      y 61
    }
  }
}
";

    #[test]
    fn a_layout_says_where_the_screen_is() {
        assert_eq!(
            parse(LAYOUT, Path::new("/skin")),
            Some(Frame {
                display: (1280.0, 2856.0),
                corner: 109.0,

                size: (1408.0, 2974.0),
                at: (60.0, 61.0),

                back: PathBuf::from("/skin/back.webp"),
                mask: Some(PathBuf::from("/skin/mask.webp")),
            })
        );
    }

    #[test]
    fn a_layout_without_a_frame_is_not_used() {
        for missing in ["back.webp", "name device", "width 1408", "height 2856"] {
            let text = LAYOUT.replace(missing, "");

            assert_eq!(parse(&text, Path::new("/skin")), None, "{missing}");
        }
    }
}
