use aether_core::{ImageData, Limits};
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// First argument that makes the application act as the decode helper.
pub const HELPER_FLAG: &str = "--decode-image";

/// Width and height of the image, then those before it was shrunk.
const HEADER: usize = 16;
const TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 5 });

/// Decodes images in a short-lived child process: the same program started
/// with [`HELPER_FLAG`]. The child gets bytes on standard input and an empty
/// environment, and is killed if it takes too long.
#[derive(Clone, Debug)]
pub struct ImageHelper {
    program: Option<PathBuf>,
}

impl ImageHelper {
    /// Uses the running executable as the helper.
    pub fn new() -> Self {
        Self { program: std::env::current_exe().ok() }
    }

    pub fn with_program(program: PathBuf) -> Self {
        Self { program: Some(program) }
    }

    /// Refuses every image.
    pub fn disabled() -> Self {
        Self { program: None }
    }

    pub fn decode(&mut self, data: &[u8], limits: &Limits) -> Option<ImageData> {
        self.decode_to_fit(data, limits, u32::MAX).map(|(image, _)| image)
    }

    /// Shrinks the image so that no side is longer than `side`. Also returns
    /// its real width and height.
    pub fn decode_to_fit(
        &mut self,
        data: &[u8],
        limits: &Limits,
        side: u32,
    ) -> Option<(ImageData, (u32, u32))> {
        if data.len() as u64 > crate::MAX_IMAGE_BYTES {
            return None;
        }
        let mut cmd = Command::new(self.program.as_ref()?);
        cmd.arg(HELPER_FLAG).arg(limits.max_image_pixels.to_string()).arg(side.to_string());
        cmd.env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
            // Windows programs cannot start without this variable.
            cmd.envs(std::env::var_os("SystemRoot").map(|v| ("SystemRoot", v)));
        }
        let mut child = cmd.spawn().ok()?;
        let (mut stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
        let max = limits.max_image_pixels as u64 * 4 + HEADER as u64;
        let (tx, rx) = mpsc::channel();
        let reader = std::thread::Builder::new().name("image-read".into()).spawn(move || {
            let mut out = Vec::new();
            let ok = stdout.take(max + 1).read_to_end(&mut out).is_ok();
            let _ = tx.send(ok.then_some(out));
        });
        // Written from a thread of its own, so that a child which stops reading
        // cannot hold up this one beyond the time limit.
        let out = std::thread::scope(|scope| {
            let write = move || {
                let _ = stdin.write_all(data);
            };
            let writer = std::thread::Builder::new().name("image-write".into());
            let started = writer.spawn_scoped(scope, write).is_ok() && reader.is_ok();
            let out = if started { rx.recv_timeout(TIMEOUT).ok().flatten() } else { None };
            if out.is_none() {
                let _ = child.kill();
            }
            out
        });
        let success = child.wait().is_ok_and(|s| s.success());
        // The child is not trusted either: check that sizes and data agree.
        let out = out.filter(|_| success)?;
        let (header, rgba) = out.split_at_checked(HEADER)?;
        let mut numbers = header.as_chunks::<4>().0.iter().map(|n| u32::from_le_bytes(*n));
        let (width, height) = (numbers.next()?, numbers.next()?);
        let real = (numbers.next()?, numbers.next()?);
        let pixels = (width as usize).checked_mul(height as usize)?;
        (pixels > 0 && pixels <= limits.max_image_pixels && rgba.len() == pixels * 4)
            .then(|| (ImageData { width, height, rgba: rgba.to_vec() }, real))
    }
}

impl Default for ImageHelper {
    fn default() -> Self {
        Self::new()
    }
}

/// Body of the helper process. Returns its exit code.
/// Takes the arguments after [`HELPER_FLAG`].
pub fn helper_main(max_pixels: Option<&str>, side: Option<&str>) -> u8 {
    let Some(max_pixels) = max_pixels.and_then(|v| v.parse::<u64>().ok()) else { return 2 };
    let Some(side) = side.and_then(|v| v.parse::<u32>().ok()) else { return 2 };
    let mut data = Vec::new();
    if std::io::stdin().take(crate::MAX_IMAGE_BYTES).read_to_end(&mut data).is_err() {
        return 1;
    }
    let Some((image, real)) = decode(&data, max_pixels, side) else { return 1 };
    let mut out = std::io::stdout().lock();
    let sent = out
        .write_all(&[image.width(), image.height(), real.0, real.1].map(u32::to_le_bytes).concat())
        .and_then(|()| out.write_all(&image))
        .and_then(|()| out.flush());
    u8::from(sent.is_err())
}

fn decode(data: &[u8], max_pixels: u64, side: u32) -> Option<(image::RgbaImage, (u32, u32))> {
    let reader = || image::ImageReader::new(Cursor::new(data)).with_guessed_format().ok();
    let (width, height) = reader()?.into_dimensions().ok()?;
    if u64::from(width) * u64::from(height) > max_pixels {
        return None;
    }
    let mut reader = reader()?;
    let mut limits = image::Limits::default();
    // Room for 16-bit RGBA and the decoder's own buffers.
    limits.max_alloc = Some(max_pixels.saturating_mul(16));
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    if width.max(height) > side {
        // Averages all pixels, which also looks better than skipping some.
        image = image.thumbnail(side, side);
    }
    Some((image.into_rgba8(), (width, height)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(w, h, image::Rgba([1, 2, 3, 4]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn decodes_within_limits() {
        let (small, real) = decode(&png(2, 1), 100, 50).unwrap();
        assert_eq!((small.into_raw(), real), (vec![1, 2, 3, 4, 1, 2, 3, 4], (2, 1)));
        let (shrunk, real) = decode(&png(20, 10), 1000, 8).unwrap();
        assert_eq!((shrunk.dimensions(), real), ((8, 4), (20, 10)));
        assert!(decode(&png(20, 10), 100, 50).is_none());
        assert!(decode(b"not an image", 100, 50).is_none());
        assert!(decode(&png(2, 1)[..30], 100, 50).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_that_stops_reading_is_stopped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stuck");
        std::fs::write(&path, "#!/bin/sh\nexec /bin/sleep 60\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut helper = ImageHelper::with_program(path);
        let began = std::time::Instant::now();
        // More than a pipe holds.
        assert_eq!(helper.decode(&vec![0; 1 << 20], &Limits::default()), None);
        assert!(began.elapsed() < Duration::from_secs(20));
        let too_big = vec![0; crate::MAX_IMAGE_BYTES as usize + 1];
        let began = std::time::Instant::now();
        assert_eq!(helper.decode(&too_big, &Limits::default()), None);
        assert!(began.elapsed() < TIMEOUT);
    }

    #[cfg(unix)]
    #[test]
    fn distrusts_the_helper() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let run = |name: &str, body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n/bin/cat >/dev/null\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            ImageHelper::with_program(path).decode(b"x", &Limits::default())
        };
        let good = run("good", r"printf '\1\0\0\0\1\0\0\0\1\0\0\0\1\0\0\0abcd'");
        assert_eq!(good, Some(ImageData { width: 1, height: 1, rgba: b"abcd".to_vec() }));
        assert_eq!(run("short", r"printf '\2\0\0\0\1\0\0\0\2\0\0\0\1\0\0\0abcd'"), None);
        assert_eq!(
            run("huge", r"printf '\377\377\377\377\377\377\377\377\1\0\0\0\1\0\0\0abcd'"),
            None
        );
        assert_eq!(run("fails", r"printf '\1\0\0\0\1\0\0\0\1\0\0\0\1\0\0\0abcd'; exit 3"), None);
        assert_eq!(run("crash", "kill -9 $$"), None);
    }
}
