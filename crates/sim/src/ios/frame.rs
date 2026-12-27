use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    common::{
        button::Usage,
        device::Device,
        screen::{
            picture::Picture,
            skin::{Button, Skin},
        },
        shape::Rect,
    },
    ios::{
        pdf::Pdf,
        screen,
        tiles::{joined, lit},
    },
};

const FRAMES: &str = "/Library/Developer/DeviceKit/Chrome";

const TILES: [&str; 8] = [
    "topLeft",
    "top",
    "topRight",
    "left",
    "right",
    "bottomLeft",
    "bottom",
    "bottomRight",
];

pub struct Model {
    pub frame_id: String,
    pub mask: Option<PathBuf>,

    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

struct Edges {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}

pub fn skin_of(device: &Device) -> io::Result<Skin> {
    skin(&screen::model(&device.udid)?)
}

pub fn skin(model: &Model) -> io::Result<Skin> {
    assert!(model.scale > 0.0);

    let name = model.frame_id.rsplit('.').next().unwrap_or_default();
    let folder = Path::new(FRAMES).join(format!("{name}.devicechrome/Contents/Resources"));
    let path = folder.join("chrome.json");

    if !path.exists() {
        return Ok(Skin::plain((model.width, model.height)));
    }

    let frame = read_frame(&path)?;

    let images = &frame["images"];
    let sizing = &images["sizing"];
    let border = Edges {
        top: number(sizing, "topHeight")?,
        left: number(sizing, "leftWidth")?,
        bottom: number(sizing, "bottomHeight")?,
        right: number(sizing, "rightWidth")?,
    };

    let padding = &images["devicePadding"];
    let margin = Edges {
        top: number(padding, "top")?,
        left: number(padding, "left")?,
        bottom: number(padding, "bottom")?,
        right: number(padding, "right")?,
    };

    let screen = Rect {
        x: margin.left + border.left,
        y: margin.top + border.top,
        width: model.width / model.scale,
        height: model.height / model.scale,
    };
    let body = Rect {
        x: margin.left,
        y: margin.top,
        width: border.left + screen.width + border.right,
        height: border.top + screen.height + border.bottom,
    };
    let size = (
        margin.left + body.width + margin.right,
        margin.top + body.height + margin.bottom,
    );

    Ok(Skin {
        shell: joined(
            &read_tiles(&folder, images)?,
            (body.width, body.height),
            model.scale,
        ),
        buttons: read_buttons(&folder, &frame, size, model.scale)?,
        hole: match &model.mask {
            Some(mask) => Some(Pdf::open(mask)?.draw((model.width, model.height))),
            None => None,
        },

        body,
        screen,
        size,
        scale_max: model.scale,
    })
}

fn read_frame(path: &Path) -> io::Result<Value> {
    let unreadable = |reason: String| {
        io::Error::other(format!(
            "could not read the device frame {}: {reason}",
            path.display()
        ))
    };
    let text = fs::read(path).map_err(|err| unreadable(err.to_string()))?;

    serde_json::from_slice(&text).map_err(|err| unreadable(err.to_string()))
}

fn read_tiles(folder: &Path, images: &Value) -> io::Result<Vec<Pdf>> {
    let tiles = TILES.iter().map(|tile| open_pdf(folder, images, tile));

    tiles.collect()
}

fn read_buttons(
    folder: &Path,
    frame: &Value,
    size: (f64, f64),
    scale: f64,
) -> io::Result<Vec<Button>> {
    let Some(inputs) = frame["inputs"].as_array() else {
        return Err(incomplete("inputs"));
    };

    let buttons = inputs.iter().map(|input| {
        let image = open_pdf(folder, input, "image")?;
        let pressed_image = open_pdf(folder, input, "imageDown")?;
        let offsets = &input["offsets"];
        let raised = match &offsets["rollover"] {
            Value::Null => &offsets["normal"],
            raised => raised,
        };

        let is_on_top = input["onTop"].as_bool().unwrap_or(false);
        let draw = |image: &Pdf| -> Picture {
            let (width, height) = image.size();
            let picture = image.draw((width * scale, height * scale));

            if is_on_top { picture } else { lit(picture) }
        };

        Ok(Button {
            usage: Usage {
                page: whole_number(input, "usagePage")?,
                code: whole_number(input, "usage")?,
                is_switch: input["type"] == "switch",
            },
            place: button_place(input, raised, image.size(), size)?,
            picture: draw(&image),

            pressed_place: button_place(input, &offsets["normal"], pressed_image.size(), size)?,
            pressed_picture: draw(&pressed_image),

            is_on_top,
            is_pressed_under: input["imageDownDrawMode"] == "compositeUnder",
        })
    });

    buttons.collect()
}

fn button_place(
    input: &Value,
    offset: &Value,
    button: (f64, f64),
    size: (f64, f64),
) -> io::Result<Rect> {
    let (x, y) = (number(offset, "x")?, number(offset, "y")?);

    let room = (size.0 - button.0, size.1 - button.1);
    let along = |room: f64| match input["align"].as_str() {
        Some("trailing") => room,
        Some("center") => room / 2.0,
        _ => 0.0,
    };

    let (x, y) = match input["anchor"].as_str() {
        Some("left") => (x, y + along(room.1)),
        Some("right") => (x + room.0, y + along(room.1)),
        Some("top") => (x + along(room.0), y),
        Some("bottom") => (x + along(room.0), y + size.1),
        _ => return Err(incomplete("anchor")),
    };

    Ok(Rect {
        x,
        y,
        width: button.0,
        height: button.1,
    })
}

fn open_pdf(folder: &Path, entry: &Value, key: &str) -> io::Result<Pdf> {
    let name = entry[key].as_str().ok_or_else(|| incomplete(key))?;

    Pdf::open(&folder.join(format!("{name}.pdf")))
}

fn number(entry: &Value, key: &str) -> io::Result<f64> {
    entry[key].as_f64().ok_or_else(|| incomplete(key))
}

fn whole_number(entry: &Value, key: &str) -> io::Result<u32> {
    let number = entry[key].as_u64().ok_or_else(|| incomplete(key))?;

    u32::try_from(number).map_err(|_| incomplete(key))
}

fn incomplete(key: &str) -> io::Error {
    io::Error::other(format!("the device frame has no {key}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn buttons_sit_on_their_side() {
        let place = |anchor: &str, align: &str, x: f64, y: f64| {
            let input = json!({"anchor": anchor, "align": align});
            let offset = json!({"x": x, "y": y});
            let rect = button_place(&input, &offset, (16.0, 64.0), (400.0, 900.0)).unwrap();

            (rect.x, rect.y)
        };

        assert_eq!(place("left", "leading", 3.0, 221.0), (3.0, 221.0));
        assert_eq!(place("right", "leading", -3.0, 262.0), (381.0, 262.0));
        assert_eq!(place("top", "trailing", -82.0, 3.0), (302.0, 3.0));
        assert_eq!(place("bottom", "center", 0.0, -90.0), (192.0, 810.0));
    }
}
