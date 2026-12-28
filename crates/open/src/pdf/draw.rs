use std::{
    io::{self, Read, Write},
    process,
};

use hayro::{
    PixmapSettings, RenderCache, RenderSettings,
    hayro_interpret::InterpreterSettings,
    hayro_syntax::{DecryptionError, LoadPdfError, Pdf, page::Page},
    render,
    vello_cpu::color::palette::css::WHITE,
};

use super::{
    bands::{Picture, RGB_BYTES},
    fonts,
    limits::{Stop, Watch},
    wire::{Ask, WIRE_VERSION, read_bytes, write_answer},
};
use crate::img::decode::FILE_SIZE_MAX;

pub const PAGES_MAX: usize = 10_000;
pub const SIZE_BYTES: usize = 2 * size_of::<f32>();

const SIDE_MAX: f32 = 10_000.0;
const PIXELS_MAX: f32 = 16.0 * 1024.0 * 1024.0;
pub const PICTURE_SIZE_MAX: u64 = 17 * 1024 * 1024 * RGB_BYTES as u64;

const RGBA_BYTES: usize = 4;

pub fn draw_pdf(version: &str) -> io::Result<()> {
    if version != WIRE_VERSION {
        process::exit(Stop::Replaced.code());
    }

    let watch = Watch::start();

    serve(&mut io::stdin().lock(), &mut io::stdout().lock(), &watch)
}

fn serve(source: &mut impl Read, out: &mut impl Write, watch: &Watch) -> io::Result<()> {
    let bytes = read_bytes(source, FILE_SIZE_MAX)?;

    let pdf = match watch.during(|| opened(bytes)) {
        Ok(pdf) => pdf,
        Err(reason) => return write_answer(out, Err(reason)),
    };
    let pages = pdf.pages();
    let settings = fonts::settings();

    let sizes: Vec<u8> = pages
        .iter()
        .map(Page::render_dimensions)
        .flat_map(|(width, height)| [width, height])
        .flat_map(f32::to_le_bytes)
        .collect();

    write_answer(out, Ok(&sizes))?;

    while let Some(ask) = Ask::read(source)? {
        let page = pages.get(ask.page as usize);

        let drawn = page
            .ok_or("there is no such page")
            .and_then(|page| watch.during(|| drawn(page, ask.width, &settings)));

        write_answer(out, drawn.as_deref().map_err(|reason| *reason))?;
    }

    Ok(())
}

fn opened(bytes: Vec<u8>) -> Result<Pdf, &'static str> {
    let pdf = Pdf::new(bytes).map_err(|err| match err {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => "it needs a password",
        LoadPdfError::Decryption(_) => "its encryption is not supported",
        LoadPdfError::Invalid => "it is damaged, or not a PDF",
    })?;

    match pdf.pages().len() {
        0 => Err("it has no pages"),
        1..=PAGES_MAX => Ok(pdf),
        _ => Err("it has too many pages"),
    }
}

pub fn sizes_in(bytes: &[u8]) -> Option<Vec<(f32, f32)>> {
    let (sizes, rest) = bytes.as_chunks::<SIZE_BYTES>();

    if sizes.is_empty() || !rest.is_empty() {
        return None;
    }

    sizes.iter().map(size_in).collect()
}

fn size_in(bytes: &[u8; SIZE_BYTES]) -> Option<(f32, f32)> {
    let (sides, _) = bytes.as_chunks::<{ size_of::<f32>() }>();
    let [width, height] = [sides[0], sides[1]].map(f32::from_le_bytes);

    (is_side(width) && is_side(height)).then_some((width, height))
}

fn is_side(side: f32) -> bool {
    side.is_finite() && side > 0.0
}

fn drawn(
    page: &Page,
    width: u32,
    interpreter: &InterpreterSettings,
) -> Result<Vec<u8>, &'static str> {
    let sides = page.render_dimensions();
    let (width, height) = pixels_for(sides, width).ok_or("its size makes no sense")?;

    let scale = |pixels: u16, side: f32| (f32::from(pixels) + 0.01) / side;
    let settings = PixmapSettings {
        x_scale: scale(width, sides.0),
        y_scale: scale(height, sides.1),
        bg_color: WHITE,
    };

    let picture = render(
        page,
        &RenderCache::new(),
        interpreter,
        &RenderSettings::default(),
        &settings,
    );

    let sides = [width, height].map(u32::from).map(u32::to_le_bytes);
    let mut answer = sides.concat();
    answer.extend(colors_of(picture.data_as_u8_slice()));

    Ok(answer)
}

pub fn pixels_for((width, height): (f32, f32), wish: u32) -> Option<(u16, u16)> {
    if !is_side(width) || !is_side(height) || wish == 0 {
        return None;
    }

    let scale = (wish as f32 / width)
        .min(SIDE_MAX / width)
        .min(SIDE_MAX / height)
        .min((PIXELS_MAX / width / height).sqrt());

    let pixels = |side: f32| (side * scale).round().max(1.0) as u16;

    Some((pixels(width), pixels(height)))
}

fn colors_of(pixels: &[u8]) -> impl Iterator<Item = u8> {
    let (pixels, _) = pixels.as_chunks::<RGBA_BYTES>();

    pixels
        .iter()
        .flat_map(|&[red, green, blue, _]| [red, green, blue])
}

pub fn picture_in(mut bytes: Vec<u8>) -> Option<Picture> {
    let ([width, height], colors) =
        bytes
            .split_first_chunk::<SIZE_BYTES>()
            .map(|(size, rest)| {
                let (sides, _) = size.as_chunks::<4>();

                ([sides[0], sides[1]].map(u32::from_le_bytes), rest)
            })?;

    let count = u64::from(width) * u64::from(height);
    let size = count.checked_mul(RGB_BYTES as u64)?;

    if size == 0 || colors.len() as u64 != size {
        return None;
    }

    bytes.drain(..SIZE_BYTES);

    Some(Picture {
        width,
        height,
        colors: bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        super::wire::{read_answer, write_bytes},
        *,
    };

    fn pdf(sizes: &[(u32, u32)]) -> Vec<u8> {
        let kids: String = (0..sizes.len())
            .map(|n| format!("{} 0 R ", n + 4))
            .collect();
        let count = sizes.len();

        let mut source = format!(
            "%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n\
             2 0 obj <</Type/Pages/Kids[{kids}]/Count {count}>> endobj\n\
             3 0 obj <</Length 23>> stream\n1 0 0 rg 0 0 9 9 re f  \nendstream endobj\n"
        );

        for (n, (width, height)) in sizes.iter().enumerate() {
            source += &format!(
                "{} 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 {width} {height}]\
                 /Contents 3 0 R>> endobj\n",
                n + 4
            );
        }

        source += "trailer <</Root 1 0 R>>\n%%EOF";

        source.into_bytes()
    }

    type Answers = Vec<Result<Vec<u8>, String>>;

    fn answers(pdf: &[u8], asks: &[(u32, u32)]) -> Answers {
        let mut sent = Vec::new();
        write_bytes(&mut sent, pdf).expect("written");

        for &(page, width) in asks {
            Ask { page, width }.write(&mut sent).expect("written");
        }

        let mut out = Vec::new();
        serve(&mut &sent[..], &mut out, &Watch::default()).expect("served");

        let mut source = &out[..];
        let mut answers = Vec::new();

        while !source.is_empty() {
            answers.push(read_answer(&mut source, PICTURE_SIZE_MAX).expect("an answer"));
        }

        answers
    }

    #[test]
    fn pages_are_drawn_at_the_width_that_was_asked_for() {
        let pdf = pdf(&[(100, 200), (300, 100)]);
        let answers = answers(&pdf, &[(1, 150), (0, 333), (2, 9), (0, 1)]);

        let sizes = sizes_in(answers[0].as_ref().expect("sizes"));
        assert_eq!(sizes, Some(vec![(100.0, 200.0), (300.0, 100.0)]));

        let size_of = |nth: usize| {
            let answer = answers[nth].clone().expect("a page");
            let picture = picture_in(answer).expect("a picture");

            (picture.width, picture.height)
        };

        assert_eq!(size_of(1), (150, 50));
        assert_eq!(size_of(2), (333, 666));
        assert_eq!(answers[3], Err("there is no such page".to_owned()));
        assert_eq!(size_of(4), (1, 2));
    }

    #[test]
    fn a_page_has_its_colors_on_white() {
        let mut answers = answers(&pdf(&[(10, 10)]), &[(0, 10)]);
        let answer = answers.swap_remove(1).expect("a page");
        let picture = picture_in(answer).expect("a picture");
        let color = |x: usize, y: usize| &picture.colors[(y * 10 + x) * RGB_BYTES..][..RGB_BYTES];

        assert_eq!(color(2, 7), [255, 0, 0]);
        assert_eq!(color(9, 0), [255, 255, 255]);
    }

    #[test]
    fn a_picture_has_as_many_colors_as_pixels() {
        let answer = |width: u32, height: u32, count: usize| {
            let mut answer = [width, height].map(u32::to_le_bytes).concat();
            answer.resize(SIZE_BYTES + count, 0);

            picture_in(answer)
        };

        assert!(answer(2, 3, 18).is_some());
        assert!(answer(2, 3, 17).is_none());
        assert!(answer(0, 3, 0).is_none());
        assert!(answer(u32::MAX, u32::MAX, 3).is_none());
        assert!(picture_in(vec![0; 7]).is_none());
    }

    #[test]
    fn what_can_not_be_opened_says_why() {
        for (source, reason) in [
            (&b"%PDF-1.4\nnothing"[..], "it is damaged, or not a PDF"),
            (b"", "it is damaged, or not a PDF"),
        ] {
            assert_eq!(answers(source, &[]), [Err(reason.to_owned())]);
        }

        let answer = answers(&pdf(&[]), &[]).swap_remove(0);
        assert!(answer.is_err(), "{answer:?}");
    }

    #[test]
    fn no_page_is_larger_than_the_limits() {
        for size in [
            (612.0, 792.0),
            (1.0, 100_000.0),
            (100_000.0, 1.0),
            (14_400.0, 14_400.0),
            (0.001, 0.001),
        ] {
            for wish in [1, 1600, u32::MAX] {
                let (width, height) = pixels_for(size, wish).expect("a size");

                assert!(width >= 1 && f32::from(width) <= SIDE_MAX);
                assert!(height >= 1 && f32::from(height) <= SIDE_MAX);
                assert!(f32::from(width) * f32::from(height) <= PIXELS_MAX * 1.01);
            }
        }

        assert_eq!(pixels_for((f32::NAN, 1.0), 9), None);
        assert_eq!(pixels_for((1.0, 1.0), 0), None);
    }

    #[test]
    fn sizes_that_make_no_sense_are_refused() {
        let bytes = |sides: [f32; 2]| sides.map(f32::to_le_bytes).concat();

        assert_eq!(sizes_in(&bytes([3.0, 4.0])), Some(vec![(3.0, 4.0)]));
        assert_eq!(sizes_in(&bytes([3.0, 0.0])), None);
        assert_eq!(sizes_in(&bytes([f32::NAN, 1.0])), None);
        assert_eq!(sizes_in(&bytes([3.0, 4.0])[..7]), None);
        assert_eq!(sizes_in(b""), None);
    }
}
