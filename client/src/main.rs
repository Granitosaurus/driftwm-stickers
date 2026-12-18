//! driftwm-sticker-window: show one image as a borderless, transparent Wayland window.
//!
//! Used by driftwm-stickers: every sticker is one of these windows, matched by a
//! `widget = "movable"` window rule on its app id. Not meant to be run by hand.
//!
//!     driftwm-sticker-window FILE --title ID [--size N] [--flip] [--control SOCKET]
//!
//! The image is scaled so its longest side is N logical pixels (default 256) and the
//! window is exactly that size. --flip mirrors it left to right.
//!
//! The window takes whatever size the compositor offers (a resize drag with a mouse binding): while
//! the drag lasts it redraws quickly from a decoded copy it keeps only for that, and once the
//! pointer rests it draws the picture properly and lets the copy go.
//!
//! With --control, the window listens on a Unix datagram socket for one-line commands, so
//! a sticker can be flipped or resized in place instead of being closed and reopened:
//!
//!     flip on | flip off      mirror the picture, or not
//!     size N                  make the longest side N logical pixels
//!
//! This talks the Wayland protocol directly (no toolkit): the picture is decoded, handed to
//! the compositor as a shared-memory buffer, and the process then just waits on its sockets.
//! That keeps a sticker to a few MB, where a GTK window costs tens. The decoded picture is
//! not kept: a command reads the file again, so a resting sticker holds only its buffer.
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixDatagram;
use std::process::exit;

use image::imageops::{self, FilterType};
use image::RgbaImage;
use rustix::event::{poll, PollFd, PollFlags};
use rustix::fs::{ftruncate, memfd_create, MemfdFlags};
use rustix::io::Errno;
use wayland_client::backend::WaylandError;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const APP_ID: &str = "org.driftwm.Sticker";
/// Up to this many logical pixels a sticker is drawn at twice its size (with a matching
/// buffer scale) when the picture has the detail for it, so it stays sharp on a scaled output
/// or a zoomed canvas. Bigger stickers are drawn 1:1: four times the pixels cost seconds and
/// tens of MB and show nothing a picture that size does not already have.
const SHARP_UP_TO: u32 = 600;
/// While a resize drag is going on, how long a pause counts as the end of it: the picture is then
/// drawn properly and the decoded copy is let go.
const SETTLE_MS: i32 = 300;
/// The decoded copy kept for resizing never has a longer side than this, so a big picture cannot
/// make a resizing sticker cost much.
const MAX_SOURCE: u32 = 2048;
/// A sticker cannot be made smaller or bigger than this (longest side, logical pixels).
const SIZE_LIMITS: (u32, u32) = (16, 4096);

/// Whether a Wayland socket error only means "not now" (a non-blocking read with nothing to
/// read, or a write to a full buffer).
fn would_block(e: &WaylandError) -> bool {
    matches!(e, WaylandError::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock)
}

/// Give memory the allocator has freed but kept back to the system.
fn release_memory() {
    // SAFETY: `malloc_trim` takes no pointers and only returns free memory to the OS.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

fn die(msg: &str) -> ! {
    eprintln!("driftwm-sticker-window: {msg}");
    exit(1)
}

struct Args {
    file: String,
    title: String,
    size: u32,
    flip: bool,
    control: Option<String>,
}

fn parse_args() -> Args {
    let usage =
        "usage: driftwm-sticker-window FILE --title ID [--size N] [--flip] [--control SOCKET]";
    let mut file = None;
    let mut args = Args {
        file: String::new(),
        title: "sticker".to_string(),
        size: 256,
        flip: false,
        control: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--title" => args.title = it.next().unwrap_or_else(|| die("--title needs a value")),
            "--control" => {
                args.control = Some(it.next().unwrap_or_else(|| die("--control needs a path")))
            }
            "--size" => {
                args.size = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|&n| n > 0)
                    .unwrap_or_else(|| die("--size needs a positive number"))
            }
            "--flip" => args.flip = true,
            "-h" | "--help" => {
                println!("{usage}");
                exit(0)
            }
            _ if a.starts_with("--") => die(&format!("unknown option {a}")),
            _ if file.is_none() => file = Some(a),
            _ => die("only one image file"),
        }
    }
    args.file = file.unwrap_or_else(|| die(usage));
    args
}

/// A picture ready to hand to the compositor.
struct Rendered {
    /// Premultiplied ARGB8888 pixels, `width * height * 4` bytes.
    data: Vec<u8>,
    width: u32,
    height: u32,
    /// How many buffer pixels make one logical pixel.
    scale: u32,
}

impl Rendered {
    #[cfg(test)]
    fn logical(&self) -> (i32, i32) {
        (
            self.width.div_ceil(self.scale) as i32,
            self.height.div_ceil(self.scale) as i32,
        )
    }
}

/// How many buffer pixels per logical pixel a sticker of `longest` logical pixels gets from a
/// picture whose own longest side is `source`.
fn buffer_scale(longest: u32, source: u32) -> u32 {
    if longest <= SHARP_UP_TO && source >= longest * 2 {
        2
    } else {
        1
    }
}

/// How carefully a picture is drawn: a resize drag needs speed, a resting sticker needs looks.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Quality {
    /// Plain bilinear at one buffer pixel per logical pixel.
    Draft,
    /// Smooth resampling, twice as sharp where the picture has the detail.
    Final,
}

/// Decode `path`. A picture longer than [`MAX_SOURCE`] is brought down to it.
fn decode(path: &str) -> Result<RgbaImage, String> {
    let img = image::open(path)
        .map_err(|e| format!("{path}: {e}"))?
        .into_rgba8();
    let (w, h) = img.dimensions();
    if w.max(h) <= MAX_SOURCE {
        return Ok(img);
    }
    let ratio = MAX_SOURCE as f64 / w.max(h) as f64;
    let (nw, nh) = (
        ((w as f64 * ratio).round() as u32).max(1),
        ((h as f64 * ratio).round() as u32).max(1),
    );
    Ok(imageops::resize(&img, nw, nh, FilterType::Triangle))
}

/// Scale `src` so its longest side is `longest` logical pixels (up or down), and optionally
/// mirror it.
fn shape(src: &RgbaImage, longest: u32, flip: bool, quality: Quality) -> Rendered {
    let (w, h) = src.dimensions();
    let (scale, filter) = match quality {
        Quality::Draft => (1, FilterType::Triangle),
        Quality::Final => (buffer_scale(longest, w.max(h)), FilterType::CatmullRom),
    };
    let ratio = (longest * scale) as f64 / w.max(h) as f64;
    let (nw, nh) = (
        ((w as f64 * ratio).round() as u32).max(1),
        ((h as f64 * ratio).round() as u32).max(1),
    );
    let img = if (nw, nh) == (w, h) {
        src.clone()
    } else {
        imageops::resize(src, nw, nh, filter)
    };
    let img = if flip {
        imageops::flip_horizontal(&img)
    } else {
        img
    };
    let (width, height) = img.dimensions();
    Rendered {
        data: to_argb8888_premultiplied(&img),
        width,
        height,
        scale,
    }
}

/// Decode `path` and draw it properly at `longest` logical pixels.
fn render(path: &str, longest: u32, flip: bool) -> Result<Rendered, String> {
    Ok(shape(&decode(path)?, longest, flip, Quality::Final))
}

/// Whether an xdg_toplevel `configure`'s state list (native-endian u32s) says the user is resizing.
fn is_resizing(states: &[u8]) -> bool {
    states.chunks_exact(4).any(|c| {
        u32::from_ne_bytes([c[0], c[1], c[2], c[3]]) == xdg_toplevel::State::Resizing as u32
    })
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

/// What a control socket can ask for.
#[derive(Debug, PartialEq)]
enum Command {
    Flip(bool),
    Size(u32),
}

fn parse_command(line: &str) -> Option<Command> {
    let mut words = line.split_whitespace();
    match (words.next()?, words.next(), words.next()) {
        ("flip", Some("on"), None) => Some(Command::Flip(true)),
        ("flip", Some("off"), None) => Some(Command::Flip(false)),
        ("size", Some(n), None) => {
            let n: u32 = n.parse().ok()?;
            Some(Command::Size(n.clamp(SIZE_LIMITS.0, SIZE_LIMITS.1)))
        }
        _ => None,
    }
}

struct State {
    surface: wl_surface::WlSurface,
    /// Held so the object lives as long as the window.
    #[allow(dead_code)]
    toplevel: xdg_toplevel::XdgToplevel,
    shm: wl_shm::WlShm,
    buffer: Option<wl_buffer::WlBuffer>,
    /// The first picture, shown once the compositor has configured the window.
    first: Option<Rendered>,
    configured: bool,
    running: bool,
    file: String,
    /// The longest side now shown, in logical pixels, and whether it is mirrored.
    longest: u32,
    flip: bool,
    /// The decoded picture, kept while a resize drag needs it.
    cache: Option<RgbaImage>,
    /// The size the compositor last asked for, not yet acted on, and whether it is a drag's.
    want: Option<(i32, i32)>,
    resizing: bool,
    /// The picture on screen was drawn in a hurry and wants drawing properly.
    draft: bool,
}

impl State {
    /// Draw the picture again at the current size and mirroring. `keep` leaves the decoded copy
    /// in memory for the next redraw (a drag); otherwise it goes, and the allocator's spare
    /// memory with it.
    fn redraw(&mut self, qh: &QueueHandle<Self>, quality: Quality, keep: bool) {
        let source = match self.cache.take() {
            Some(source) => source,
            None => match decode(&self.file) {
                Ok(source) => source,
                Err(e) => return eprintln!("driftwm-sticker-window: {e}"),
            },
        };
        let picture = shape(&source, self.longest, self.flip, quality);
        self.draft = quality == Quality::Draft;
        if keep {
            self.cache = Some(source);
        } else {
            drop(source);
        }
        self.present(qh, picture);
    }

    /// Show `picture`: a new buffer replaces the old one, and the window takes the new size.
    fn present(&mut self, qh: &QueueHandle<Self>, picture: Rendered) {
        let fd = memfd_create("driftwm-sticker", MemfdFlags::CLOEXEC)
            .unwrap_or_else(|e| die(&format!("memfd: {e}")));
        ftruncate(&fd, picture.data.len() as u64).unwrap_or_else(|e| die(&format!("memfd: {e}")));
        let mut file = std::fs::File::from(fd);
        file.write_all(&picture.data)
            .unwrap_or_else(|e| die(&format!("memfd: {e}")));
        let pool = self
            .shm
            .create_pool(file.as_fd(), picture.data.len() as i32, qh, ());
        let (w, h) = (picture.width as i32, picture.height as i32);
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, ());
        pool.destroy();

        self.surface.set_buffer_scale(picture.scale as i32);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage(0, 0, i32::MAX, i32::MAX);
        self.surface.commit();
        if let Some(old) = self.buffer.replace(buffer) {
            old.destroy();
        }
        // Decoding and resizing leave the allocator holding megabytes it no longer uses; a resting
        // sticker should cost what its buffer costs.
        drop(picture);
        if self.cache.is_none() {
            release_memory();
        }
    }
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
        qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            if !state.configured {
                state.configured = true;
                if let Some(picture) = state.first.take() {
                    state.present(qh, picture);
                }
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
        match event {
            xdg_toplevel::Event::Close => state.running = false,
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                // 0 x 0 means "pick your own size". Acted on in the main loop, once, however
                // many of these a drag sends.
                if width > 0 && height > 0 {
                    state.want = Some((width, height));
                }
                state.resizing = is_resizing(&states);
            }
            _ => {}
        }
    }
}

// Nothing to do for these: buffers are replaced, never recycled.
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

/// A control socket that removes its file when the window is gone.
struct Control {
    socket: UnixDatagram,
    path: String,
}

impl Control {
    fn bind(path: &str) -> Control {
        let _ = std::fs::remove_file(path);
        let socket = UnixDatagram::bind(path).unwrap_or_else(|e| die(&format!("{path}: {e}")));
        socket
            .set_nonblocking(true)
            .unwrap_or_else(|e| die(&format!("{path}: {e}")));
        Control {
            socket,
            path: path.to_string(),
        }
    }

    /// Every command waiting on the socket.
    fn pending(&self) -> Vec<Command> {
        let mut commands = Vec::new();
        let mut buf = [0u8; 128];
        while let Ok(n) = self.socket.recv(&mut buf) {
            if let Some(c) = std::str::from_utf8(&buf[..n]).ok().and_then(parse_command) {
                commands.push(c);
            }
        }
        commands
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `driftwm-sticker-window send SOCKET MESSAGE...`: tell a running sticker window (started with
/// --control SOCKET) what to do. Exits 1 when nothing is listening there.
fn send_command(args: &[String]) -> ! {
    let [socket, words @ ..] = args else {
        die("usage: driftwm-sticker-window send SOCKET MESSAGE...")
    };
    let sender = UnixDatagram::unbound().unwrap_or_else(|e| die(&e.to_string()));
    match sender.send_to(words.join(" ").as_bytes(), socket) {
        Ok(_) => exit(0),
        Err(e) => {
            eprintln!("driftwm-sticker-window: {socket}: {e}");
            exit(1)
        }
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("send") {
        send_command(&argv[1..]);
    }
    let args = parse_args();
    let first = render(&args.file, args.size, args.flip).unwrap_or_else(|e| die(&e));

    let conn = Connection::connect_to_env()
        .unwrap_or_else(|e| die(&format!("cannot reach the compositor: {e}")));
    let (globals, mut queue) =
        registry_queue_init::<State>(&conn).unwrap_or_else(|e| die(&e.to_string()));
    let qh = queue.handle();
    // Version 3 is the first with `set_buffer_scale`.
    let compositor: wl_compositor::WlCompositor = globals
        .bind(&qh, 3..=4, ())
        .unwrap_or_else(|_| die("no wl_compositor (version 3 or newer)"));
    let shm: wl_shm::WlShm = globals
        .bind(&qh, 1..=1, ())
        .unwrap_or_else(|_| die("no wl_shm"));
    let wm_base: xdg_wm_base::XdgWmBase = globals
        .bind(&qh, 1..=6, ())
        .unwrap_or_else(|_| die("no xdg_wm_base"));

    let surface = compositor.create_surface(&qh, ());
    let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_title(args.title);
    toplevel.set_app_id(APP_ID.to_string());
    surface.commit();

    let control = args.control.as_deref().map(Control::bind);
    let mut state = State {
        surface,
        toplevel,
        shm,
        buffer: None,
        first: Some(first),
        configured: false,
        running: true,
        file: args.file,
        longest: args.size,
        flip: args.flip,
        cache: None,
        want: None,
        resizing: false,
        draft: false,
    };

    while state.running {
        queue
            .dispatch_pending(&mut state)
            .unwrap_or_else(|e| die(&format!("lost the compositor: {e}")));
        // The compositor may just have closed the window: do not go back to sleep on that.
        if !state.running {
            break;
        }
        // The compositor offered a size (a resize drag): follow it. A drag sends many; this acts on
        // the last of them, drawing in a hurry while it goes on.
        if let (true, Some((w, h))) = (state.configured, state.want.take()) {
            let longest = (w.max(h) as u32).clamp(SIZE_LIMITS.0, SIZE_LIMITS.1);
            if longest != state.longest {
                state.longest = longest;
                let drag = state.resizing;
                let quality = if drag { Quality::Draft } else { Quality::Final };
                state.redraw(&qh, quality, drag);
            } else if !state.resizing && state.draft {
                state.redraw(&qh, Quality::Final, false);
            }
        }
        // A full socket is not an error: wait for it to drain, with the requests still queued.
        let flush_blocked = match queue.flush() {
            Ok(()) => false,
            Err(e) if would_block(&e) => true,
            Err(e) => die(&format!("lost the compositor: {e}")),
        };
        // None means events arrived meanwhile: dispatch them before sleeping.
        let Some(guard) = queue.prepare_read() else {
            continue;
        };

        // Sleep until the compositor or the control socket has something to say.
        let timed_out;
        let (wayland_ready, control_ready) = {
            let wayland_fd = guard.connection_fd();
            let wayland_flags = if flush_blocked {
                PollFlags::IN | PollFlags::OUT
            } else {
                PollFlags::IN
            };
            let mut fds = vec![PollFd::new(&wayland_fd, wayland_flags)];
            if let Some(c) = &control {
                fds.push(PollFd::new(&c.socket, PollFlags::IN));
            }
            // Asleep for good, unless a drag has left work to settle.
            let timeout = if state.cache.is_some() || state.draft {
                SETTLE_MS
            } else {
                -1
            };
            let ready = match poll(&mut fds, timeout) {
                Ok(n) => n,
                Err(Errno::INTR) => continue,
                Err(e) => die(&format!("poll: {e}")),
            };
            timed_out = ready == 0;
            (
                fds[0].revents().contains(PollFlags::IN),
                fds.get(1)
                    .is_some_and(|f| f.revents().contains(PollFlags::IN)),
            )
        };
        if wayland_ready {
            // The socket is non-blocking: a wake-up with nothing to read is not an error.
            match guard.read() {
                Err(e) if !would_block(&e) => die(&format!("lost the compositor: {e}")),
                _ => {}
            }
        } else {
            drop(guard);
        }

        // A pause after a drag: draw the picture properly, and let the decoded copy go.
        if timed_out && state.configured {
            if state.draft {
                state.redraw(&qh, Quality::Final, false);
            } else if state.cache.take().is_some() {
                release_memory();
            }
        }

        if let (true, Some(c)) = (control_ready, &control) {
            let mut changed = false;
            for command in c.pending() {
                match command {
                    Command::Flip(on) => changed |= std::mem::replace(&mut state.flip, on) != on,
                    Command::Size(n) => changed |= std::mem::replace(&mut state.longest, n) != n,
                }
            }
            if changed && state.configured {
                state.redraw(&qh, Quality::Final, false);
            }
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
    fn small_stickers_with_detail_are_drawn_twice_as_sharp_and_big_ones_are_not() {
        assert_eq!(
            buffer_scale(256, 600),
            2,
            "small, and the picture has the pixels"
        );
        assert_eq!(
            buffer_scale(256, 400),
            1,
            "the picture has no more detail than that"
        );
        assert_eq!(buffer_scale(1894, 5000), 1, "big stickers are drawn 1:1");
        assert_eq!(buffer_scale(600, 1200), 2, "the limit itself still gets it");
        assert_eq!(buffer_scale(601, 1202), 1);
    }

    #[test]
    fn scales_the_longest_side_and_keeps_the_aspect() {
        let dir = scratch("scale");
        let path = dir.join("wide.png");
        RgbaImage::from_pixel(100, 50, Rgba([1, 2, 3, 255]))
            .save(&path)
            .unwrap();
        let up = render(path.to_str().unwrap(), 200, false).unwrap();
        assert_eq!(
            (up.width, up.height, up.scale),
            (200, 100, 1),
            "up to the longest side"
        );
        let down = render(path.to_str().unwrap(), 20, false).unwrap();
        assert_eq!(
            (down.width, down.height, down.scale),
            (40, 20, 2),
            "and down, drawn twice as sharp as it shows"
        );
        assert_eq!(down.logical(), (20, 10));
        let sharp = render(path.to_str().unwrap(), 50, false).unwrap();
        assert_eq!(
            (sharp.width, sharp.height, sharp.scale),
            (100, 50, 2),
            "twice the pixels when the picture has them"
        );
        assert_eq!(sharp.logical(), (50, 25), "and the window is still 50 wide");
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
        let shown = render(path.to_str().unwrap(), 2, true).unwrap();
        assert_eq!(
            &shown.data[0..4],
            &[255, 0, 0, 255],
            "left pixel is now the blue one, as B G R A"
        );
        assert_eq!(&shown.data[4..8], &[0, 0, 255, 255]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_draft_is_drawn_at_one_pixel_per_logical_pixel_and_a_final_may_be_sharper() {
        let src = RgbaImage::from_pixel(1000, 500, Rgba([9, 9, 9, 255]));
        let draft = shape(&src, 200, false, Quality::Draft);
        assert_eq!(
            (draft.width, draft.height, draft.scale),
            (200, 100, 1),
            "a draft costs the pixels you see"
        );
        let fin = shape(&src, 200, false, Quality::Final);
        assert_eq!(
            (fin.width, fin.height, fin.scale),
            (400, 200, 2),
            "the final one has the detail to be twice as sharp"
        );
        assert_eq!(
            draft.logical(),
            fin.logical(),
            "and both are the same size on screen"
        );
    }

    #[test]
    fn a_resize_drag_is_recognised_from_the_configure_state_list() {
        let list = |states: &[xdg_toplevel::State]| -> Vec<u8> {
            states
                .iter()
                .flat_map(|s| (*s as u32).to_ne_bytes())
                .collect()
        };
        assert!(is_resizing(&list(&[
            xdg_toplevel::State::Activated,
            xdg_toplevel::State::Resizing
        ])));
        assert!(!is_resizing(&list(&[xdg_toplevel::State::Activated])));
        assert!(!is_resizing(&[]), "an empty list is not a resize");
        assert!(!is_resizing(&[3, 0]), "and half a word is not read");
    }

    #[test]
    fn a_big_picture_is_brought_down_to_the_cap_when_decoded() {
        let dir = scratch("cap");
        let path = dir.join("huge.png");
        RgbaImage::from_pixel(MAX_SOURCE * 2, MAX_SOURCE, Rgba([1, 2, 3, 255]))
            .save(&path)
            .unwrap();
        assert_eq!(
            decode(path.to_str().unwrap()).unwrap().dimensions(),
            (MAX_SOURCE, MAX_SOURCE / 2),
            "the copy kept for resizing is bounded"
        );
        let small = dir.join("small.png");
        RgbaImage::from_pixel(10, 5, Rgba([1, 2, 3, 255]))
            .save(&small)
            .unwrap();
        assert_eq!(
            decode(small.to_str().unwrap()).unwrap().dimensions(),
            (10, 5)
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn commands_are_parsed_strictly() {
        assert_eq!(parse_command("flip on"), Some(Command::Flip(true)));
        assert_eq!(parse_command("flip off\n"), Some(Command::Flip(false)));
        assert_eq!(parse_command("size 300"), Some(Command::Size(300)));
        assert_eq!(
            parse_command("size 1"),
            Some(Command::Size(SIZE_LIMITS.0)),
            "clamped up"
        );
        assert_eq!(
            parse_command("size 99999"),
            Some(Command::Size(SIZE_LIMITS.1)),
            "and down"
        );
        for bad in [
            "",
            "flip",
            "flip maybe",
            "size",
            "size big",
            "size 3 4",
            "flop on",
        ] {
            assert_eq!(parse_command(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_control_socket_delivers_commands_and_cleans_up_after_itself() {
        let dir = scratch("control");
        let path = dir.join("c.sock");
        let path = path.to_str().unwrap();
        {
            let control = Control::bind(path);
            let client = UnixDatagram::unbound().unwrap();
            client.send_to(b"size 400", path).unwrap();
            client.send_to(b"nonsense", path).unwrap();
            client.send_to(b"flip on", path).unwrap();
            assert_eq!(
                control.pending(),
                vec![Command::Size(400), Command::Flip(true)],
                "bad lines are skipped"
            );
            assert_eq!(control.pending(), vec![], "and nothing is delivered twice");
        }
        assert!(
            !std::path::Path::new(path).exists(),
            "the socket file goes with the window"
        );
        std::fs::remove_dir_all(dir).ok();
    }
}
