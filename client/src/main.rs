//! driftwm-sticker-window: show one image as a borderless, transparent Wayland window.
//!
//! Used by driftwm-stickers: every sticker is one of these windows, matched by a
//! `widget = "movable"` window rule on its app id. Not meant to be run by hand.
//!
//!     driftwm-sticker-window FILE --title ID [--size N] [--flip]
//!
//! The image is scaled so its longest side is N logical pixels (default 256) and the
//! window is exactly that size. --flip mirrors it left to right.
//!
//! This talks the Wayland protocol directly (no toolkit): the picture is decoded once,
//! handed to the compositor as a shared-memory buffer, and the process then just waits
//! on the socket. That keeps a sticker to a few MB, where a GTK window costs tens.
use std::io::Write;
use std::os::fd::AsFd;
use std::process::exit;

use image::imageops::{self, FilterType};
use image::RgbaImage;
use rustix::fs::{ftruncate, memfd_create, MemfdFlags};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const APP_ID: &str = "org.driftwm.Sticker";
/// The picture is drawn at this multiple of its logical size and shown with a matching
/// buffer scale, so it stays sharp on a scaled output or a zoomed canvas.
const BUFFER_SCALE: u32 = 2;

fn die(msg: &str) -> ! {
    eprintln!("driftwm-sticker-window: {msg}");
    exit(1)
}

struct Args {
    file: String,
    title: String,
    size: u32,
    flip: bool,
}

fn parse_args() -> Args {
    let mut file = None;
    let (mut title, mut size, mut flip) = ("sticker".to_string(), 256u32, false);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--title" => title = it.next().unwrap_or_else(|| die("--title needs a value")),
            "--size" => {
                size = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|&n| n > 0)
                    .unwrap_or_else(|| die("--size needs a positive number"))
            }
            "--flip" => flip = true,
            "-h" | "--help" => {
                println!("usage: driftwm-sticker-window FILE --title ID [--size N] [--flip]");
                exit(0)
            }
            _ if a.starts_with("--") => die(&format!("unknown option {a}")),
            _ if file.is_none() => file = Some(a),
            _ => die("only one image file"),
        }
    }
    Args {
        file: file.unwrap_or_else(|| {
            die("usage: driftwm-sticker-window FILE --title ID [--size N] [--flip]")
        }),
        title,
        size,
        flip,
    }
}

/// Decode `path`, scale it so its longest side is `longest` pixels (up or down), and
/// optionally mirror it.
fn load(path: &str, longest: u32, flip: bool) -> RgbaImage {
    let img = image::open(path)
        .unwrap_or_else(|e| die(&format!("{path}: {e}")))
        .into_rgba8();
    let (w, h) = img.dimensions();
    let scale = longest as f64 / w.max(h) as f64;
    let (nw, nh) = (
        ((w as f64 * scale).round() as u32).max(1),
        ((h as f64 * scale).round() as u32).max(1),
    );
    let img = if (nw, nh) == (w, h) {
        img
    } else {
        imageops::resize(&img, nw, nh, FilterType::Lanczos3)
    };
    if flip {
        imageops::flip_horizontal(&img)
    } else {
        img
    }
}

/// RGBA to what `wl_shm` calls ARGB8888: premultiplied, bytes B, G, R, A.
fn to_argb8888_premultiplied(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::with_capacity(img.as_raw().len());
    for px in img.pixels() {
        let [r, g, b, a] = px.0;
        let mul = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
        out.extend_from_slice(&[mul(b), mul(g), mul(r), a]);
    }
    out
}

struct State {
    surface: wl_surface::WlSurface,
    buffer: wl_buffer::WlBuffer,
    configured: bool,
    running: bool,
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        state: &mut Self,
        xdg: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            if !state.configured {
                state.configured = true;
                state.surface.attach(Some(&state.buffer), 0, 0);
                state.surface.commit();
            }
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Close = event {
            state.running = false;
        }
    }
}

// Nothing to do for these: the fixed-size buffer is never resized or recycled.
macro_rules! ignore_events {
    ($($proxy:ty => $data:ty),* $(,)?) => {$(
        impl Dispatch<$proxy, $data> for State {
            fn event(
                _: &mut Self,
                _: &$proxy,
                _: <$proxy as wayland_client::Proxy>::Event,
                _: &$data,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}
ignore_events! {
    wl_registry::WlRegistry => GlobalListContents,
    wl_compositor::WlCompositor => (),
    wl_surface::WlSurface => (),
    wl_shm::WlShm => (),
    wl_shm_pool::WlShmPool => (),
    wl_buffer::WlBuffer => (),
}

fn main() {
    let args = parse_args();
    let img = load(&args.file, args.size * BUFFER_SCALE, args.flip);
    let (w, h) = img.dimensions();
    let (logical_w, logical_h) = (w.div_ceil(BUFFER_SCALE), h.div_ceil(BUFFER_SCALE));
    let data = to_argb8888_premultiplied(&img);
    drop(img);

    let conn = Connection::connect_to_env()
        .unwrap_or_else(|e| die(&format!("cannot reach the compositor: {e}")));
    let (globals, mut queue) =
        registry_queue_init::<State>(&conn).unwrap_or_else(|e| die(&e.to_string()));
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals
        .bind(&qh, 1..=4, ())
        .unwrap_or_else(|_| die("no wl_compositor"));
    let shm: wl_shm::WlShm = globals
        .bind(&qh, 1..=1, ())
        .unwrap_or_else(|_| die("no wl_shm"));
    let wm_base: xdg_wm_base::XdgWmBase = globals
        .bind(&qh, 1..=6, ())
        .unwrap_or_else(|_| die("no xdg_wm_base"));

    // The pixels go into an anonymous shared-memory file the compositor maps.
    let fd = memfd_create("driftwm-sticker", MemfdFlags::CLOEXEC)
        .unwrap_or_else(|e| die(&format!("memfd: {e}")));
    ftruncate(&fd, data.len() as u64).unwrap_or_else(|e| die(&format!("memfd: {e}")));
    let mut file = std::fs::File::from(fd);
    file.write_all(&data)
        .unwrap_or_else(|e| die(&format!("memfd: {e}")));
    let pool = shm.create_pool(file.as_fd(), data.len() as i32, &qh, ());
    let buffer = pool.create_buffer(
        0,
        w as i32,
        h as i32,
        (w * 4) as i32,
        wl_shm::Format::Argb8888,
        &qh,
        (),
    );
    pool.destroy();
    drop(data);

    let surface = compositor.create_surface(&qh, ());
    surface.set_buffer_scale(BUFFER_SCALE as i32);
    let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_title(args.title);
    toplevel.set_app_id(APP_ID.to_string());
    // A fixed size: the picture is not resampled when the compositor offers another one.
    toplevel.set_min_size(logical_w as i32, logical_h as i32);
    toplevel.set_max_size(logical_w as i32, logical_h as i32);
    surface.commit();

    let mut state = State {
        surface,
        buffer,
        configured: false,
        running: true,
    };
    while state.running {
        if let Err(e) = queue.blocking_dispatch(&mut state) {
            die(&format!("lost the compositor: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sticker-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn premultiplies_and_reorders_to_bgra() {
        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(0, 0, Rgba([200, 100, 50, 255]));
        img.put_pixel(1, 0, Rgba([200, 100, 50, 128]));
        let out = to_argb8888_premultiplied(&img);
        assert_eq!(
            &out[0..4],
            &[50, 100, 200, 255],
            "opaque pixels keep their colour, as B G R A"
        );
        assert_eq!(
            &out[4..8],
            &[25, 50, 100, 128],
            "half-transparent pixels are halved"
        );
    }

    #[test]
    fn fully_transparent_pixels_are_all_zero() {
        let mut img = RgbaImage::new(1, 1);
        img.put_pixel(0, 0, Rgba([255, 255, 255, 0]));
        assert_eq!(to_argb8888_premultiplied(&img), vec![0, 0, 0, 0]);
    }

    #[test]
    fn scales_the_longest_side_and_keeps_the_aspect() {
        let dir = scratch("scale");
        let path = dir.join("wide.png");
        RgbaImage::from_pixel(100, 50, Rgba([1, 2, 3, 255]))
            .save(&path)
            .unwrap();
        assert_eq!(
            load(path.to_str().unwrap(), 200, false).dimensions(),
            (200, 100),
            "up to the longest side"
        );
        assert_eq!(
            load(path.to_str().unwrap(), 20, false).dimensions(),
            (20, 10),
            "and down"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn flip_mirrors_left_to_right() {
        let dir = scratch("flip");
        let path = dir.join("two.png");
        let mut src = RgbaImage::new(2, 1);
        src.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        src.put_pixel(1, 0, Rgba([0, 0, 255, 255]));
        src.save(&path).unwrap();
        let img = load(path.to_str().unwrap(), 2, true);
        assert_eq!(img.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(img.get_pixel(1, 0).0, [255, 0, 0, 255]);
        std::fs::remove_dir_all(dir).ok();
    }
}
