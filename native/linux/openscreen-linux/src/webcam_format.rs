//! Which capture mode to drive a V4L2 camera at.
//!
//! Left alone, a camera answers with its default mode, whatever quality was asked for: 640x480 on
//! some, uncompressed 720p at 10 fps on others that also do it at 30 in MJPEG.

use std::os::fd::AsRawFd;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebcamFormat {
    /// FFmpeg's `-input_format` name.
    pub input_format: &'static str,
    pub compressed: bool,
    pub width: u32,
    pub height: u32,
    /// 0 when the driver does not say.
    pub fps: u32,
}

impl WebcamFormat {
    fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

/// The most a compressed mode may cost to decode, in pixels per second: 1080p at 30.
const MAX_DECODED_PIXELS_PER_SECOND: u64 = 1920 * 1080 * 30;

/// Same rules, in the same order, as `chooseWebcamFormat` in the Windows capture helper
/// (`electron/native/wgc-capture/src/webcam_format.cpp`): what decodes cheaply, then what fits the
/// target, then the frame rate, then the size, then uncompressed, then the lowest rate that still
/// reaches the target.
pub fn choose_webcam_format(
    available: &[WebcamFormat],
    target_width: u32,
    target_height: u32,
    target_fps: u32,
) -> Option<WebcamFormat> {
    let decodable = |f: &WebcamFormat| {
        let fps = if f.fps > 0 { f.fps } else { target_fps };
        !f.compressed || f.pixels() * u64::from(fps) <= MAX_DECODED_PIXELS_PER_SECOND
    };
    let fits = |f: &WebcamFormat| f.width <= target_width && f.height <= target_height;

    let any_decodable = available.iter().any(decodable);
    let eligible = || available.iter().filter(|f| !any_decodable || decodable(f));
    let any_fits = eligible().any(fits);

    eligible()
        .filter(|f| fits(f) == any_fits)
        .copied()
        .max_by_key(|f| {
            // Nothing fits: the smallest one, so there is the least to scale down.
            let size = if any_fits {
                f.pixels() as i64
            } else {
                -(f.pixels() as i64)
            };
            // Equal up to here, two rates either both reach the target or are the same.
            (
                f.fps.min(target_fps),
                size,
                !f.compressed,
                std::cmp::Reverse(f.fps),
            )
        })
}

const VIDIOC_ENUM_FMT: u32 = 0xC040_5602;
const VIDIOC_ENUM_FRAMESIZES: u32 = 0xC02C_564A;
const VIDIOC_ENUM_FRAMEINTERVALS: u32 = 0xC034_564B;
const V4L2_BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const V4L2_FRMSIZE_TYPE_DISCRETE: u32 = 1;

fn ffmpeg_input_format(fourcc: u32) -> Option<(&'static str, bool)> {
    Some(match &fourcc.to_le_bytes() {
        b"MJPG" | b"JPEG" => ("mjpeg", true),
        b"H264" => ("h264", true),
        b"YUYV" => ("yuyv422", false),
        b"UYVY" => ("uyvy422", false),
        b"NV12" => ("nv12", false),
        b"YU12" => ("yuv420p", false),
        b"RGB3" => ("rgb24", false),
        b"BGR3" => ("bgr24", false),
        _ => return None,
    })
}

/// The fixed-size modes a camera advertises. Empty when it cannot be asked, or only has size ranges.
pub fn webcam_formats(device: &Path) -> Vec<WebcamFormat> {
    let mut out = Vec::new();
    let Ok(file) = std::fs::File::open(device) else {
        return out;
    };
    // The three structs are only made of 32-bit fields, apart from a name nothing reads here.
    fn query<const N: usize>(file: &std::fs::File, request: u32, arg: &mut [u32; N]) -> bool {
        // SAFETY: `N` words is the size encoded in `request`, and `file` stays open.
        unsafe { libc::ioctl(file.as_raw_fd(), request as _, arg.as_mut_ptr()) == 0 }
    }

    for format_index in 0.. {
        // v4l2_fmtdesc: index, type, flags, description[32 bytes], pixelformat, ...
        let mut format = [0u32; 16];
        format[0] = format_index;
        format[1] = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        if !query(&file, VIDIOC_ENUM_FMT, &mut format) {
            break;
        }
        let fourcc = format[11];
        let Some((input_format, compressed)) = ffmpeg_input_format(fourcc) else {
            continue;
        };
        for size_index in 0.. {
            // v4l2_frmsizeenum: index, pixel_format, type, width, height, ...
            let mut size = [0u32; 11];
            size[0] = size_index;
            size[1] = fourcc;
            if !query(&file, VIDIOC_ENUM_FRAMESIZES, &mut size)
                || size[2] != V4L2_FRMSIZE_TYPE_DISCRETE
            {
                break;
            }
            let (width, height) = (size[3], size[4]);
            let mut push = |fps| {
                out.push(WebcamFormat {
                    input_format,
                    compressed,
                    width,
                    height,
                    fps,
                });
            };
            for rate_index in 0.. {
                // v4l2_frmivalenum: index, pixel_format, width, height, type, then the interval, or
                // the shortest one of a range.
                let mut rate = [0u32; 13];
                rate[..4].copy_from_slice(&[rate_index, fourcc, width, height]);
                if !query(&file, VIDIOC_ENUM_FRAMEINTERVALS, &mut rate) {
                    if rate_index == 0 {
                        push(0);
                    }
                    break;
                }
                let (seconds, per) = (rate[5].max(1), rate[6]);
                push((per + seconds / 2) / seconds);
                if rate[4] != V4L2_FRMSIZE_TYPE_DISCRETE {
                    break;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(width: u32, height: u32, fps: u32) -> WebcamFormat {
        WebcamFormat {
            input_format: "yuyv422",
            compressed: false,
            width,
            height,
            fps,
        }
    }

    fn mjpeg(width: u32, height: u32, fps: u32) -> WebcamFormat {
        WebcamFormat {
            input_format: "mjpeg",
            compressed: true,
            ..raw(width, height, fps)
        }
    }

    #[test]
    fn picks_the_mode_that_matches_the_chosen_quality() {
        let brio = [
            raw(640, 480, 30),
            mjpeg(1280, 720, 30),
            raw(1920, 1080, 5),
            mjpeg(1920, 1080, 60),
            mjpeg(1920, 1080, 30),
            raw(2560, 1440, 30),
            mjpeg(3840, 2160, 30),
        ];
        let pick = |w, h| choose_webcam_format(&brio, w, h, 30);
        assert_eq!(pick(1920, 1080), Some(mjpeg(1920, 1080, 30)));
        assert_eq!(pick(2560, 1440), Some(raw(2560, 1440, 30)));
        // 4K MJPEG costs too much to decode next to a screen recording.
        assert_eq!(pick(3840, 2160), Some(raw(2560, 1440, 30)));
    }

    #[test]
    fn takes_the_frame_rate_before_the_size_and_never_a_mode_above_the_target() {
        // The laptop camera that recorded at 10 fps.
        let laptop = [raw(1280, 720, 10), raw(640, 480, 30), mjpeg(1280, 720, 30)];
        assert_eq!(
            choose_webcam_format(&laptop, 3840, 2160, 30),
            Some(mjpeg(1280, 720, 30))
        );
        // Nothing fits: the smallest mode is scaled down.
        let big = [raw(3840, 2160, 30), raw(2560, 1440, 30)];
        assert_eq!(
            choose_webcam_format(&big, 1920, 1080, 30),
            Some(raw(2560, 1440, 30))
        );
        // Same picture either way: no decoding, and the lowest rate that is enough.
        let same = [mjpeg(1280, 720, 30), raw(1280, 720, 60), raw(1280, 720, 30)];
        assert_eq!(
            choose_webcam_format(&same, 1920, 1080, 30),
            Some(raw(1280, 720, 30))
        );
        assert_eq!(choose_webcam_format(&[], 1920, 1080, 30), None);
    }
}
