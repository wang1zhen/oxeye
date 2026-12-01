//! Throwaway probe: can arboard 3.7.0, the clipboard crate Oxeye's egui build
//! already resolves, host a known RGBA image from a GPUI-shaped process?
//!
//! Wayland: run with WAYLAND_DISPLAY set and DISPLAY unset; arboard uses the
//! data-control protocol. X11: DISPLAY set and WAYLAND_DISPLAY unset.
//!
//! The probe owns the clipboard for as long as it runs. It copies generation 0,
//! prints CLIPBOARD_READY, re-copies on every stdin line (CLIPBOARD_UPDATE), and
//! after stdin closes keeps serving for CLIPBOARD_HOLD_SECS (default 20).
//!
//! Pixels: 32x24 RGBA, quadrants red/green/blue/white, pixel (0,0) is
//! (gen, gen, gen, 255). No user data is involved.

#[cfg(target_os = "linux")]
fn main() {
    if let Err(error) = linux::run() {
        eprintln!("CLIPBOARD_ERROR {error}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("CLIPBOARD_ERROR linux-only probe");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
mod linux {
    use std::borrow::Cow;
    use std::io::{self, BufRead, Write};
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::{thread, time::Duration};

    const WIDTH: usize = 32;
    const HEIGHT: usize = 24;

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        let hold: u64 = std::env::var("CLIPBOARD_HOLD_SECS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(20);
        let mut clipboard = arboard::Clipboard::new()?;
        let mut generation: u8 = 0;
        copy(&mut clipboard, generation)?;
        println!("CLIPBOARD_READY gen={generation} width={WIDTH} height={HEIGHT}");
        io::stdout().flush()?;

        let (requests, incoming) = mpsc::channel::<()>();
        thread::spawn(move || {
            for _ in io::stdin().lock().lines() {
                if requests.send(()).is_err() {
                    break;
                }
            }
        });

        loop {
            match incoming.recv_timeout(Duration::from_millis(100)) {
                Ok(()) => {
                    generation = generation.wrapping_add(1);
                    copy(&mut clipboard, generation)?;
                    println!("CLIPBOARD_UPDATE gen={generation}");
                    io::stdout().flush()?;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    thread::sleep(Duration::from_secs(hold));
                    break;
                }
            }
        }
        println!("CLIPBOARD_DONE");
        Ok(())
    }

    fn copy(clipboard: &mut arboard::Clipboard, generation: u8) -> Result<(), arboard::Error> {
        clipboard.set_image(arboard::ImageData {
            width: WIDTH,
            height: HEIGHT,
            bytes: Cow::Owned(pixels(generation)),
        })
    }

    fn pixels(generation: u8) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(WIDTH * HEIGHT * 4);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let [red, green, blue] = if (x, y) == (0, 0) {
                    [generation; 3]
                } else if x < WIDTH / 2 && y < HEIGHT / 2 {
                    [255, 0, 0]
                } else if y < HEIGHT / 2 {
                    [0, 255, 0]
                } else if x < WIDTH / 2 {
                    [0, 0, 255]
                } else {
                    [255, 255, 255]
                };
                bytes.extend_from_slice(&[red, green, blue, 255]);
            }
        }
        bytes
    }
}
