//! Synchronous bridge to the Windows decoder on the wallpaper worker.
use super::{ColorImage, Duration, Frame, Message, Path, SyncSender};
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;

const INVALID: &str = "Can’t play this MP4. Try an H.264 video supported by Windows.";

unsafe extern "C" {
    fn spotifast_video(
        path: *const u16,
        side: u32,
        user: *const c_void,
        present: unsafe extern "C" fn(*const c_void, *const u8, u32, u32, i64) -> i32,
    ) -> i32;
}

unsafe extern "C" fn present(
    user: *const c_void,
    data: *const u8,
    width: u32,
    height: u32,
    ticks: i64,
) -> i32 {
    let size = [width as usize, height as usize];
    // SAFETY: The caller owns a tightly packed RGBA buffer for this call.
    // Dimensions are checked against the texture limit before decoding.
    let pixels = unsafe { std::slice::from_raw_parts(data, size[0] * size[1] * 4) };
    // SAFETY: stream passes its borrowed sender to the synchronous reader.
    let sender = unsafe { &*user.cast::<SyncSender<Message>>() };
    let frame = Frame {
        image: ColorImage::from_rgba_premultiplied(size, pixels),
        // Media Foundation durations are in units of 100 ns.
        delay: Duration::from_nanos(ticks.clamp(83_333, 100_000_000) as u64 * 100),
    };
    i32::from(sender.send(Ok(frame)).is_ok())
}

pub(super) fn stream(
    path: &Path,
    side: u32,
    sender: &SyncSender<Message>,
) -> Result<(), &'static str> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: The reader calls present on this thread, retains no pointers
    // after returning and exits when the active wallpaper receiver is dropped.
    let hr = unsafe {
        spotifast_video(
            path.as_ptr(),
            side,
            std::ptr::from_ref(sender).cast(),
            present,
        )
    };
    if hr < 0 {
        log::warn!("Wallpaper decoder stopped (HRESULT {hr:08x})");
        return Err(INVALID);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn wallpaper_mp4_streams_different_opaque_frames_and_stops_on_removal() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/assets/images/milkdrop.mp4");
        let (send, receive) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || super::super::load(&path, 320, &send));
        let next = || {
            receive
                .recv_timeout(Duration::from_secs(15))
                .unwrap()
                .unwrap()
        };
        let first = next();
        let [w, h] = first.image.resolution();
        assert_eq!(w.max(h), 320);
        assert!(first.image.pixels().iter().all(|pixel| pixel.a() == 255));
        assert!(!first.delay.is_zero());
        assert!((0..30).any(|_| next().image.pixels() != first.image.pixels()));
        drop(receive);
        worker.join().unwrap().unwrap();
    }

    #[test]
    fn wallpaper_mp4_rejects_a_non_video_without_publishing_frames() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("LICENSE");
        let (send, receive) = mpsc::sync_channel(1);
        assert!(stream(&path, 320, &send).is_err());
        assert!(receive.try_recv().is_err());
    }
}
