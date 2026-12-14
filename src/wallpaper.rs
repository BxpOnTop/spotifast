//! Local wallpaper for the main page. Decode on demand with a single frame
//! of lookahead. Dropping the receiver stops any video or GIF decoder.
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

use egui::{Color32, ColorImage, Rect, TextureHandle, TextureOptions, Vec2};
use image::{AnimationDecoder, ImageDecoder, ImageFormat, RgbaImage};

const MAX_FILE: u64 = 32 * 1024 * 1024;
const INVALID: &str = "Choose a valid PNG, JPEG, WebP or GIF wallpaper.";
const TOO_BIG: &str = "This wallpaper is too large. Choose a smaller image.";
const UNAVAILABLE: &str = "Couldn’t read the wallpaper. Choose an available local file.";

#[cfg(all(windows, feature = "video-wallpaper"))]
mod video;

#[cfg(all(windows, feature = "video-wallpaper"))]
pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "mp4"];
#[cfg(not(all(windows, feature = "video-wallpaper")))]
pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];

// Trilinear minification keeps fine detail stable when a large image is
// displayed at a fraction of its resolution. Clamp the edges of the crop.
const FILTER: TextureOptions =
    TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));

struct Frame {
    image: ColorImage,
    delay: Duration,
}
type Message = Result<Frame, &'static str>;

#[derive(Default)]
pub(crate) struct Wallpaper {
    initialized: bool,
    selection: Option<PathBuf>,
    pending: Option<(PathBuf, Receiver<Message>)>,
    texture: Option<TextureHandle>,
    animation: Option<(Instant, Receiver<Message>)>,
}

impl Wallpaper {
    pub fn select(&mut self, path: PathBuf) {
        self.selection = Some(path);
    }

    pub fn loading(&self) -> bool {
        self.pending.is_some() || self.selection.is_some()
    }

    // Only accept a new path after its first frame has decoded. An invalid
    // selection keeps the previous texture, animation and saved preference.
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        saved: Option<&Path>,
    ) -> Result<Option<PathBuf>, &'static str> {
        let restore = !self.initialized;
        self.initialized = true;
        if let Some(path) = self
            .selection
            .take()
            .or_else(|| saved.filter(|_| restore).map(Path::to_owned))
        {
            let side = ctx.input(|i| i.max_texture_side).clamp(1, 4096) as u32;
            let file = path.clone();
            let (sender, receiver) = mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("wallpaper".into())
                .spawn(move || {
                    if let Err(error) = load(&file, side, &sender) {
                        let _ = sender.send(Err(error));
                    }
                })
                .map_err(|_| UNAVAILABLE)?;
            self.pending = Some((path, receiver));
        }
        let Some((path, receiver)) = self.pending.take() else {
            return Ok(None);
        };
        match receiver.try_recv() {
            Ok(result) => {
                let frame = result?;
                self.texture = Some(ctx.load_texture("wallpaper", frame.image, FILTER));
                self.animation =
                    (!frame.delay.is_zero()).then(|| (Instant::now() + frame.delay, receiver));
                Ok(Some(path))
            }
            Err(TryRecvError::Empty) => {
                self.pending = Some((path, receiver));
                ctx.request_repaint_after(Duration::from_millis(30));
                Ok(None)
            }
            Err(TryRecvError::Disconnected) => Err(INVALID),
        }
    }

    pub fn paint(&mut self, ui: &egui::Ui, rect: Rect, opacity: u8) -> bool {
        let Some(texture) = self.texture.as_mut() else {
            return false;
        };
        if opacity == 0 || !rect.is_positive() {
            return false;
        }
        if !crate::motion::reduced(ui.ctx())
            && !ui.ctx().input(|i| i.viewport().minimized.unwrap_or(false))
            && let Some((due, receiver)) = &mut self.animation
        {
            let now = Instant::now();
            if now >= *due {
                match receiver.try_recv() {
                    Ok(Ok(frame)) => {
                        texture.set(frame.image, FILTER);
                        // Keep the original cadence across display refreshes,
                        // but never race through a backlog after a long pause.
                        *due = if now.duration_since(*due) >= frame.delay {
                            now + frame.delay
                        } else {
                            *due + frame.delay
                        };
                    }
                    Err(TryRecvError::Empty) => *due = now + Duration::from_millis(12),
                    // Single-frame GIF or damaged video. Keep the last good frame.
                    _ => self.animation = None,
                }
            }
            if let Some((due, _)) = &self.animation {
                ui.ctx()
                    .request_repaint_after(due.saturating_duration_since(now));
            }
        }
        let alpha = (u16::from(opacity.min(100)) * 255 / 100) as u8;
        ui.painter().image(
            texture.id(),
            rect,
            crop(texture.resolution_vec2(), rect.size()),
            Color32::from_white_alpha(alpha),
        );
        true
    }
}

fn crop(image: Vec2, area: Vec2) -> Rect {
    // Compute a fresh UV crop from the original dimensions every paint.
    // One axis always fills the available span. No resampling on resize.
    let scale = (area.x / image.x).max(area.y / image.y);
    let span = (area / (image * scale)).min(Vec2::splat(1.0));
    Rect::from_center_size(egui::pos2(0.5, 0.5), span)
}

fn load(path: &Path, side: u32, sender: &SyncSender<Message>) -> Result<(), &'static str> {
    if path.to_str().is_none() || !path.is_file() {
        return Err(UNAVAILABLE);
    }
    #[cfg(all(windows, feature = "video-wallpaper"))]
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
    {
        return video::stream(path, side.min(2560), sender);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE + 1).read_to_end(&mut bytes))
        .map_err(|_| UNAVAILABLE)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(TOO_BIG);
    }
    decode(&bytes, side, sender)
}

fn pixels(image: RgbaImage, side: u32) -> ColorImage {
    let image = if image.width().max(image.height()) > side {
        image::DynamicImage::ImageRgba8(image)
            .thumbnail(side, side)
            .into_rgba8()
    } else {
        image
    };
    ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

fn decode(bytes: &[u8], side: u32, sender: &SyncSender<Message>) -> Result<(), &'static str> {
    let format = image::guess_format(bytes).map_err(|_| INVALID)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    match format {
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP => {
            let image =
                crate::playlist_cover::decode(bytes, format, limits).map_err(|_| INVALID)?;
            let _ = sender.send(Ok(Frame {
                image: pixels(image.into_rgba8(), side),
                delay: Duration::ZERO,
            }));
            Ok(())
        }
        ImageFormat::Gif => loop {
            let mut decoder =
                image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
            decoder.set_limits(limits.clone()).map_err(|_| TOO_BIG)?;
            let (width, height) = decoder.dimensions();
            if width == 0 || height == 0 {
                return Err(INVALID);
            }
            if decoder.total_bytes() > 40 * 1024 * 1024 {
                return Err(TOO_BIG);
            }
            let mut count = 0;
            for frame in decoder.into_frames() {
                let frame = frame.map_err(|_| INVALID)?;
                let (ms, divisor) = frame.delay().numer_denom_ms();
                let delay = Duration::from_millis(u64::from((ms / divisor).max(33)));
                let image = pixels(frame.into_buffer(), side.min(1920));
                if sender.send(Ok(Frame { image, delay })).is_err() {
                    return Ok(());
                }
                count += 1;
            }
            match count {
                0 => return Err(INVALID),
                1 => return Ok(()),
                _ => continue,
            }
        },
        _ => Err(INVALID),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_crop_preserves_aspect_ratio_and_centre() {
        let square = Vec2::splat(400.0);
        let wide = egui::vec2(800.0, 400.0);
        let middle = egui::pos2(0.5, 0.5);
        assert_eq!(
            crop(square, wide),
            Rect::from_center_size(middle, egui::vec2(1.0, 0.5))
        );
        assert_eq!(
            crop(wide, square),
            Rect::from_center_size(middle, egui::vec2(0.5, 1.0))
        );
        assert_eq!(
            crop(square, square),
            Rect::from_center_size(middle, Vec2::splat(1.0))
        );
    }

    #[test]
    fn wallpaper_fills_every_size_without_stretching_or_sampling_outside_the_frame() {
        for source in [(3840, 2160), (480, 853), (512, 512), (2560, 1080)] {
            let image = egui::vec2(source.0 as f32, source.1 as f32);
            for width in (200..=3200).step_by(17) {
                for height in [250, 651, 1080, 1920] {
                    let area = egui::vec2(width as f32, height as f32);
                    let uv = crop(image, area);
                    assert!(uv.min.x >= 0.0 && uv.min.y >= 0.0);
                    assert!(uv.max.x <= 1.0 && uv.max.y <= 1.0);
                    assert!((uv.center() - Vec2::splat(0.5).to_pos2()).length() < 1e-6);
                    assert!((uv.width().max(uv.height()) - 1.0).abs() < 1e-6);
                    let scale = area / (image * uv.size());
                    assert!((scale.x / scale.y - 1.0).abs() < 1e-5);
                }
            }
        }
    }

    #[test]
    fn wallpaper_rejects_bad_data_and_decodes_supported_stills() {
        let (sender, receiver) = mpsc::sync_channel(1);
        assert!(decode(b"not an image", 32, &sender).is_err());
        for format in [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP] {
            let mut file = Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(64, 32)
                .write_to(&mut file, format)
                .unwrap();
            decode(file.get_ref(), 32, &sender).unwrap();
            let frame = receiver.try_recv().unwrap().unwrap();
            assert_eq!(frame.image.resolution(), [32, 16]);
            assert_eq!(frame.delay, Duration::ZERO);
        }
    }

    #[test]
    fn wallpaper_restores_and_an_invalid_replacement_keeps_the_texture() {
        let ctx = egui::Context::default();
        let mut wallpaper = Wallpaper::default();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/macos/icon-1024.png");
        let wait = |wallpaper: &mut Wallpaper| {
            let until = Instant::now() + Duration::from_secs(10);
            loop {
                let result = wallpaper.update(&ctx, Some(&path));
                if !wallpaper.loading() {
                    return result;
                }
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        assert_eq!(wait(&mut wallpaper), Ok(Some(path.clone())));
        let first = wallpaper.texture.as_ref().unwrap().id();
        wallpaper.select(path.with_extension("missing"));
        assert_eq!(wait(&mut wallpaper), Err(UNAVAILABLE));
        assert_eq!(wallpaper.texture.as_ref().unwrap().id(), first);
        assert_eq!(wallpaper.update(&ctx, Some(&path)), Ok(None));
        assert!(!wallpaper.loading());
    }

    #[test]
    fn wallpaper_gif_repeats_and_stops_when_replaced() {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for red in [0, 255] {
                let pixel = RgbaImage::from_pixel(1, 1, image::Rgba([red, 0, 0, 255]));
                encoder
                    .encode_frame(image::Frame::from_parts(
                        pixel,
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(80, 1),
                    ))
                    .unwrap();
            }
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || decode(&bytes, 32, &sender));
        for red in [0, 255, 0] {
            let frame = receiver
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap();
            assert_eq!(frame.image.pixels()[0].r(), red);
            assert_eq!(frame.delay, Duration::from_millis(80));
        }
        drop(receiver);
        worker.join().unwrap().unwrap();
    }
}
