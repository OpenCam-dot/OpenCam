//! FFmpeg가 이 PC와 영상 크기로 실제로 한 장을 만들 수 있는지 확인한다.
//! 목록에 있는 인코더도 드라이버, 크기, 동시 사용 수 때문에 열리지 않을 수 있다.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    Cpu,
    Nvidia,
    Intel,
    Amd,
}

pub fn quantizer(quality: u8) -> u32 {
    (51.0 - quality.min(100) as f32 * 0.4).round() as u32
}

impl Encoder {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "libx264",
            Self::Nvidia => "h264_nvenc",
            Self::Intel => "h264_qsv",
            Self::Amd => "h264_amf",
        }
    }

    pub fn configure(self, cmd: &mut Command, quality: u8, live: bool) {
        let q = quantizer(quality).to_string();
        cmd.args(["-c:v", self.name()]);
        match self {
            Self::Cpu => {
                cmd.args(["-preset", if live { "veryfast" } else { "medium" }, "-crf", &q, "-pix_fmt", "yuv420p"])
            }
            Self::Nvidia => {
                cmd.args(["-preset", if live { "p3" } else { "p5" }, "-rc", "constqp", "-qp", &q, "-pix_fmt", "nv12"])
            }
            Self::Intel => {
                cmd.args(["-preset", if live { "faster" } else { "medium" }, "-global_quality", &q, "-pix_fmt", "nv12"])
            }
            Self::Amd => cmd.args([
                "-quality",
                if live { "speed" } else { "balanced" },
                "-rc",
                "cqp",
                "-qp_i",
                &q,
                "-qp_p",
                &q,
                "-qp_b",
                &q,
                "-pix_fmt",
                "nv12",
            ]),
        };
    }
}

fn select(mut usable: impl FnMut(Encoder) -> bool) -> Encoder {
    [Encoder::Nvidia, Encoder::Intel, Encoder::Amd].into_iter().find(|&e| usable(e)).unwrap_or(Encoder::Cpu)
}

/// 검사 영상은 검은색 한 장이다. 화면을 캡처하거나 디스크에 쓰지 않는다.
pub fn choose(gpu: bool, w: u32, h: u32, fps: (u64, u64), quality: u8, live: bool, stop: impl Fn() -> bool) -> Encoder {
    if !gpu || w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Encoder::Cpu;
    }
    select(|enc| {
        if stop() {
            return false;
        }
        let Ok(mut cmd) = opencam_media::command() else { return false };
        let color = format!(
            "color=black:s={}x{}:r={}/{},format=rgba",
            w.next_multiple_of(2),
            h.next_multiple_of(2),
            fps.0,
            fps.1
        );
        cmd.args(["-v", "error", "-f", "lavfi", "-i", &color, "-frames:v", "1"]);
        enc.configure(&mut cmd, quality, live);
        cmd.args(["-f", "null", "-"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        probe(&mut cmd, Duration::from_secs(2), &stop)
    })
}

fn probe(cmd: &mut Command, limit: Duration, stop: impl Fn() -> bool) -> bool {
    let Ok(mut child) = cmd.spawn() else { return false };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if !stop() && start.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_first_working_device_or_cpu() {
        let mut seen = Vec::new();
        assert_eq!(
            select(|e| {
                seen.push(e);
                e == Encoder::Intel
            }),
            Encoder::Intel
        );
        assert_eq!(seen, [Encoder::Nvidia, Encoder::Intel]);
        assert_eq!(select(|e| e == Encoder::Amd), Encoder::Amd);
        assert_eq!(select(|_| false), Encoder::Cpu);
        assert_eq!(choose(false, 1920, 1080, (60, 1), 90, true, || false), Encoder::Cpu);
        assert_eq!(choose(true, 1920, 1080, (60, 1), 90, true, || true), Encoder::Cpu);
    }

    #[test]
    fn probe_and_real_command_use_matching_quality() {
        for enc in [Encoder::Cpu, Encoder::Nvidia, Encoder::Intel, Encoder::Amd] {
            for live in [false, true] {
                let mut cmd = opencam_media::command().unwrap();
                let offset = cmd.get_args().len();
                enc.configure(&mut cmd, 90, live);
                let args: Vec<_> = cmd.get_args().skip(offset).map(|s| s.to_str().unwrap()).collect();
                assert_eq!(&args[..2], &["-c:v", enc.name()]);
                assert!(args.contains(&"15"));
                assert_eq!(args.contains(&"-crf"), enc == Encoder::Cpu);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn cancelling_a_probe_does_not_wait_for_the_driver_timeout() {
        // 실제 장치 대신 검은 화면을 실시간으로 만드는 명령을 중단한다.
        let mut cmd = opencam_media::command().unwrap();
        cmd.args(["-v", "error", "-re", "-f", "lavfi", "-i", "color=black:s=16x16:r=10", "-t", "6", "-f", "null", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let start = Instant::now();
        assert!(!probe(&mut cmd, Duration::from_secs(5), || start.elapsed() >= Duration::from_millis(150)));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[cfg(unix)]
    #[test]
    fn stuck_probe_is_reaped() {
        let mut cmd = Command::new("sleep");
        cmd.arg("5");
        let start = Instant::now();
        assert!(!probe(&mut cmd, Duration::from_millis(30), || false));
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
