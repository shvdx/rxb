use std::io;

use pic_scale::{
    ImageSize, ImageStore, ImageStoreMut, PicScaleError, Resampling, ResamplingFunction, Scaler,
    ThreadingPolicy,
};

use crate::common::shape::Size;

pub fn scale_rgb(
    source: (&[u8], Size),
    _scratch: &mut Vec<u8>,
    target: (&mut [u8], Size),
) -> io::Result<()> {
    let plan = smooth().plan_rgb_resampling(sides(source.1), sides(target.1));

    plan.and_then(|plan| run(&*plan, source, target))
        .map_err(failed)
}

pub fn scale_rgba(source: (&[u8], Size), target: (&mut [u8], Size)) -> io::Result<()> {
    let plan = smooth().plan_rgba_resampling(sides(source.1), sides(target.1), false);

    plan.and_then(|plan| run(&*plan, source, target))
        .map_err(failed)
}

fn smooth() -> Scaler {
    Scaler::new(ResamplingFunction::Lanczos3).set_threading_policy(ThreadingPolicy::Single)
}

fn sides((width, height): Size) -> ImageSize {
    ImageSize::new(width, height)
}

fn run<const COLORS: usize>(
    plan: &Resampling<u8, COLORS>,
    (source, (source_width, source_height)): (&[u8], Size),
    (target, (width, height)): (&mut [u8], Size),
) -> Result<(), PicScaleError> {
    let source = ImageStore::borrow(source, source_width, source_height)?;
    let mut target = ImageStoreMut::borrow(target, width, height)?;

    plan.resample(&source, &mut target)
}

fn failed(err: PicScaleError) -> io::Error {
    io::Error::other(format!("could not scale the picture: {err}"))
}
