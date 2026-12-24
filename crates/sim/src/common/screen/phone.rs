use std::{io, time::Duration};

use crate::{
    android::{droid::Droid, live::Emulator},
    common::{
        button::Usage,
        device::{Device, Platform},
        finger::Touch,
        keys::{Keys, Stroke},
        screen::{picture::Scaler, pixel, skin::Skin},
        shape::Point,
        turn::Turn,
        typist::Clipboard,
    },
    ios::{self, hid::Hid, screen::Screen},
};

pub enum Phone {
    Ios {
        screen: Screen,
        hid: Option<Hid>,
    },
    Android {
        droid: Droid,
        emulator: Emulator,
        scaler: Scaler,
    },
}

impl Phone {
    pub fn connect(device: &Device) -> io::Result<Phone> {
        match device.platform {
            Platform::Ios => Ok(Phone::Ios {
                screen: Screen::connect(&device.udid)?,
                hid: None,
            }),
            Platform::Android => {
                let (droid, emulator) = Droid::connect(device)?;

                Ok(Phone::Android {
                    droid,
                    emulator,
                    scaler: Scaler::default(),
                })
            }
        }
    }

    pub fn skin(&self) -> io::Result<Skin> {
        match self {
            Phone::Ios { screen, .. } => ios::frame::skin(&screen.model()?),
            Phone::Android { emulator, .. } => pixel::skin(emulator),
        }
    }

    pub fn keys(&self) -> Keys {
        match self {
            Phone::Ios { .. } => Keys::default(),
            Phone::Android { .. } => Keys::repeating(),
        }
    }

    pub fn clipboard(&self, device: &Device) -> Clipboard {
        match self {
            Phone::Ios { .. } => ios::live::clipboard(&device.udid),
            Phone::Android { droid, .. } => droid.clipboard(),
        }
    }

    pub fn is_booted(&self) -> io::Result<bool> {
        match self {
            Phone::Ios { screen, .. } => screen.is_booted(),
            Phone::Android { droid, .. } => Ok(droid.is_booted()),
        }
    }

    pub fn has_changed(&mut self, wait: Duration) -> io::Result<bool> {
        match self {
            Phone::Ios { screen, .. } => screen.has_changed(wait),
            Phone::Android { droid, .. } => droid.has_changed(wait),
        }
    }

    pub fn size(&self) -> Option<(usize, usize)> {
        match self {
            Phone::Ios { screen, .. } => screen.size(),
            Phone::Android { droid, .. } => droid.size(),
        }
    }

    pub fn has_turned(&mut self) -> io::Result<bool> {
        match self {
            Phone::Ios { screen, .. } => screen.has_turned(),
            Phone::Android { .. } => Ok(false),
        }
    }

    pub fn turn(&self) -> Option<Turn> {
        match self {
            Phone::Ios { .. } => None,
            Phone::Android { droid, .. } => Some(droid.turn()),
        }
    }

    pub fn home_edge(&self, at: Point) -> io::Result<Option<Turn>> {
        match self {
            Phone::Ios { screen, .. } => screen.home_edge(at),
            Phone::Android { .. } => Ok(None),
        }
    }

    pub fn keep_keyboard(&self) -> io::Result<()> {
        match self {
            Phone::Ios { screen, .. } => screen.keep_keyboard(),
            Phone::Android { .. } => Ok(()),
        }
    }

    pub fn will_show(&mut self, size: (usize, usize)) -> io::Result<()> {
        match self {
            Phone::Ios { .. } => Ok(()),
            Phone::Android { droid, .. } => droid.ask(size),
        }
    }

    pub fn copy_scaled(&mut self, size: (usize, usize), turn: Turn) -> io::Result<&[u8]> {
        match self {
            Phone::Ios { screen, .. } => screen.copy_scaled(size, turn),
            Phone::Android { droid, scaler, .. } => {
                droid.show(|colors, shown| scaler.scale(colors, shown, size))?;

                Ok(scaler.colors())
            }
        }
    }

    pub fn send(
        &mut self,
        touches: &[Touch],
        buttons: &[(Usage, bool)],
        strokes: &[Stroke],
    ) -> io::Result<()> {
        match self {
            Phone::Ios { screen, hid } => {
                let connected = match hid.take() {
                    Some(hid) => hid,
                    None => screen.input()?,
                };

                send_all(&connected, touches, buttons, strokes)?;
                *hid = Some(connected);
            }
            Phone::Android { droid, .. } => {
                for (usage, is_down) in buttons {
                    droid.button(*usage, *is_down)?;
                }

                for touch in touches {
                    droid.touch(*touch)?;
                }

                for stroke in strokes {
                    droid.key(*stroke)?;
                }
            }
        }

        Ok(())
    }

    pub fn input_error(&mut self) -> Option<String> {
        match self {
            Phone::Ios { hid, .. } => {
                let error = hid.as_ref().and_then(Hid::error)?;
                *hid = None;

                Some(error)
            }
            Phone::Android { droid, .. } => droid.input_error(),
        }
    }
}

fn send_all(
    hid: &Hid,
    touches: &[Touch],
    buttons: &[(Usage, bool)],
    strokes: &[Stroke],
) -> io::Result<()> {
    for (usage, is_down) in buttons {
        hid.button(*usage, *is_down)?;
    }

    for touch in touches {
        hid.touch(*touch)?;
    }

    for stroke in strokes {
        hid.key(*stroke)?;
    }

    Ok(())
}
