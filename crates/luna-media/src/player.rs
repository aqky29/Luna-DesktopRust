use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use image::{Frame, RgbaImage};

use crate::probe::probe_video;

pub const PREVIEW_FPS: f64 = 30.0;

pub struct PlaybackFrame {
    pub pts_sec: f64,
    pub frame: Frame,
}

struct AudioEngine {
    stop_tx: Option<mpsc::Sender<()>>,
    sample_rate: u32,
    played_frames: Arc<AtomicU64>,
    audio_started: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

/// Persistent FFmpeg raw BGRA streaming player + real-time CPAL audio clock.
///
/// Decodes video continuously in a single FFmpeg process (`rawvideo bgra` at 30 FPS)
/// without PNG encode/decode overhead, paired with a synchronized FFmpeg PCM stream
/// played through the OS default audio device via `cpal`.
pub struct RealtimePlayer {
    start_sec: f64,
    duration_sec: f64,
    speed: f64,
    started_at: Instant,
    stop_flag: Arc<AtomicBool>,
    video_eof: Arc<AtomicBool>,
    video_child: Arc<Mutex<Option<Child>>>,
    frame_rx: mpsc::Receiver<PlaybackFrame>,
    pending_frame: Option<PlaybackFrame>,
    audio: Option<AudioEngine>,
}

impl RealtimePlayer {
    pub fn start(
        video_path: &Path,
        start_sec: f64,
        speed: f64,
        muted: bool,
        max_dim: u32,
    ) -> Result<Self> {
        let info = probe_video(video_path)?;
        let safe_speed = speed.clamp(0.25, 4.0);
        let safe_start = start_sec.clamp(0.0, info.duration.max(0.0));
        let (out_w, out_h) = compute_preview_size(info.width, info.height, max_dim);

        let stop_flag = Arc::new(AtomicBool::new(false));
        let video_eof = Arc::new(AtomicBool::new(false));

        let video_child = spawn_video_stream(video_path, safe_start, safe_speed, out_w, out_h)?;
        let video_child_arc = Arc::new(Mutex::new(Some(video_child)));

        // Bounded capacity keeps RAM under ~4 MB and prevents FFmpeg from racing ahead.
        let (frame_tx, frame_rx) = mpsc::sync_channel::<PlaybackFrame>(4);

        let mut stdout = {
            let mut guard = video_child_arc.lock().unwrap();
            guard
                .as_mut()
                .and_then(|c| c.stdout.take())
                .ok_or_else(|| anyhow!("Failed to capture FFmpeg video stdout"))?
        };

        let stop_reader = Arc::clone(&stop_flag);
        let eof_reader = Arc::clone(&video_eof);
        let frame_bytes = (out_w as usize) * (out_h as usize) * 4;

        thread::Builder::new()
            .name("luna-video-stream".to_string())
            .spawn(move || {
                let mut frame_index: u64 = 0;
                loop {
                    if stop_reader.load(Ordering::Relaxed) {
                        break;
                    }
                    let mut buf = vec![0u8; frame_bytes];
                    if read_exact_or_stop(&mut stdout, &mut buf, &stop_reader).is_err() {
                        break;
                    }
                    let Some(img) = RgbaImage::from_raw(out_w, out_h, buf) else {
                        break;
                    };
                    let pts_sec = safe_start + (frame_index as f64 / PREVIEW_FPS) * safe_speed;
                    frame_index += 1;
                    let pkt = PlaybackFrame {
                        pts_sec,
                        frame: Frame::new(img),
                    };
                    if frame_tx.send(pkt).is_err() {
                        break;
                    }
                }
                eof_reader.store(true, Ordering::Relaxed);
            })
            .context("Failed to spawn video stream reader thread")?;

        let audio = if !muted && info.has_audio {
            start_audio_engine(video_path, safe_start, safe_speed, Arc::clone(&stop_flag)).ok()
        } else {
            None
        };

        Ok(Self {
            start_sec: safe_start,
            duration_sec: info.duration.max(0.1),
            speed: safe_speed,
            started_at: Instant::now(),
            stop_flag,
            video_eof,
            video_child: video_child_arc,
            frame_rx,
            pending_frame: None,
            audio,
        })
    }

    /// Current playback timestamp in source-video seconds.
    /// Driven by CPAL's hardware audio sample clock when audio is playing,
    /// falling back to monotonic wall time when muted or silent.
    pub fn current_time_sec(&self) -> f64 {
        let elapsed_out = if let Some(ref audio) = self.audio {
            if audio.audio_started.load(Ordering::Relaxed) && audio.sample_rate > 0 {
                audio.played_frames.load(Ordering::Relaxed) as f64 / audio.sample_rate as f64
            } else {
                self.started_at.elapsed().as_secs_f64()
            }
        } else {
            self.started_at.elapsed().as_secs_f64()
        };

        (self.start_sec + elapsed_out * self.speed).min(self.duration_sec)
    }

    pub fn is_finished(&self) -> bool {
        (self.video_eof.load(Ordering::Relaxed) && self.pending_frame.is_none())
            || self.current_time_sec() >= self.duration_sec - 0.02
    }

    /// Returns the newest decoded frame whose PTS is due at `current_time_sec()`,
    /// dropping any frames that fell behind the audio clock so A/V never drifts.
    pub fn poll_frame(&mut self) -> Option<PlaybackFrame> {
        let now_pts = self.current_time_sec();
        let tolerance = 0.018 * self.speed.max(1.0);

        let mut latest_due: Option<PlaybackFrame> = None;

        if let Some(pending) = self.pending_frame.take() {
            if pending.pts_sec <= now_pts + tolerance {
                latest_due = Some(pending);
            } else {
                self.pending_frame = Some(pending);
                return None;
            }
        }

        loop {
            match self.frame_rx.try_recv() {
                Ok(pkt) => {
                    if pkt.pts_sec <= now_pts + tolerance {
                        latest_due = Some(pkt);
                    } else {
                        self.pending_frame = Some(pkt);
                        break;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.video_eof.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }

        latest_due
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        kill_child(&self.video_child);
        if let Some(mut audio) = self.audio.take() {
            kill_child(&audio.child);
            if let Some(tx) = audio.stop_tx.take() {
                let _ = tx.send(());
            }
        }
    }
}

impl Drop for RealtimePlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn compute_preview_size(src_w: u32, src_h: u32, max_dim: u32) -> (u32, u32) {
    let w = if src_w == 0 { 640 } else { src_w };
    let h = if src_h == 0 { 360 } else { src_h };
    let max_side = w.max(h) as f64;
    let limit = max_dim.max(160) as f64;
    let scale = if max_side > limit { limit / max_side } else { 1.0 };
    let mut out_w = ((w as f64 * scale).round() as u32).max(16);
    let mut out_h = ((h as f64 * scale).round() as u32).max(16);
    // Keep dimensions even for FFmpeg swscale alignment.
    out_w &= !1;
    out_h &= !1;
    (out_w.max(16), out_h.max(16))
}

fn spawn_video_stream(
    video_path: &Path,
    start_sec: f64,
    speed: f64,
    out_w: u32,
    out_h: u32,
) -> Result<Child> {
    let ts = format!("{start_sec:.3}");
    let vf = if (speed - 1.0).abs() > 0.01 {
        format!(
            "setpts=PTS/{speed:.4},scale={out_w}:{out_h}:flags=fast_bilinear,fps={PREVIEW_FPS:.0}"
        )
    } else {
        format!("scale={out_w}:{out_h}:flags=fast_bilinear,fps={PREVIEW_FPS:.0}")
    };

    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-ss",
        &ts,
        "-i",
    ])
    .arg(video_path)
    .args([
        "-an",
        "-sn",
        "-dn",
        "-vf",
        &vf,
        "-f",
        "rawvideo",
        "-pix_fmt",
        "bgra",
        "pipe:1",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    cmd.spawn().context("Failed to spawn FFmpeg rawvideo stream")
}

fn build_atempo_chain(speed: f64) -> String {
    let mut rem = speed.clamp(0.25, 4.0);
    let mut filters = Vec::new();
    while rem > 2.0 + 1e-3 {
        filters.push("atempo=2.0".to_string());
        rem /= 2.0;
    }
    while rem < 0.5 - 1e-3 {
        filters.push("atempo=0.5".to_string());
        rem /= 0.5;
    }
    filters.push(format!("atempo={rem:.4}"));
    filters.join(",")
}

fn start_audio_engine(
    video_path: &Path,
    start_sec: f64,
    speed: f64,
    stop_flag: Arc<AtomicBool>,
) -> Result<AudioEngine> {
    let (init_tx, init_rx) = mpsc::channel::<Result<(u32, usize)>>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();

    let played_frames = Arc::new(AtomicU64::new(0));
    let audio_started = Arc::new(AtomicBool::new(false));
    let ring_holder: Arc<Mutex<Option<Arc<Mutex<VecDeque<f32>>>>>> = Arc::new(Mutex::new(None));

    let played_for_thread = Arc::clone(&played_frames);
    let started_for_thread = Arc::clone(&audio_started);
    let ring_holder_thread = Arc::clone(&ring_holder);

    // Keep cpal::Stream on the exact thread that creates it so WASAPI COM
    // apartment rules are respected and RealtimePlayer stays Send without unsafe.
    thread::Builder::new()
        .name("luna-cpal-host".to_string())
        .spawn(move || {
            let setup = (|| -> Result<(Stream, u32, usize)> {
                let host = cpal::default_host();
                let device = host
                    .default_output_device()
                    .ok_or_else(|| anyhow!("No audio output device found"))?;
                let default_cfg = device
                    .default_output_config()
                    .context("Could not query audio output config")?;
                let sample_format = default_cfg.sample_format();
                let stream_cfg: StreamConfig = default_cfg.into();
                let channels = stream_cfg.channels as usize;
                let sample_rate = stream_cfg.sample_rate.0;

                let max_samples = (sample_rate as usize) * channels * 2 / 5;
                let ring = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(max_samples)));
                if let Ok(mut guard) = ring_holder_thread.lock() {
                    *guard = Some(Arc::clone(&ring));
                }

                let err_fn = |_err| {};
                let stream = match sample_format {
                    SampleFormat::F32 => build_typed_stream::<f32>(
                        &device,
                        &stream_cfg,
                        ring,
                        played_for_thread,
                        started_for_thread,
                        channels,
                        |s| s.clamp(-1.0, 1.0),
                        err_fn,
                    )?,
                    SampleFormat::I16 => build_typed_stream::<i16>(
                        &device,
                        &stream_cfg,
                        ring,
                        played_for_thread,
                        started_for_thread,
                        channels,
                        |s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16,
                        err_fn,
                    )?,
                    SampleFormat::U16 => build_typed_stream::<u16>(
                        &device,
                        &stream_cfg,
                        ring,
                        played_for_thread,
                        started_for_thread,
                        channels,
                        |s| (((s.clamp(-1.0, 1.0) * 0.5) + 0.5) * u16::MAX as f32) as u16,
                        err_fn,
                    )?,
                    other => return Err(anyhow!("Unsupported audio sample format: {other:?}")),
                };

                stream.play().context("Failed to start CPAL audio stream")?;
                Ok((stream, sample_rate, channels))
            })();

            match setup {
                Ok((stream, sample_rate, channels)) => {
                    let _ = init_tx.send(Ok((sample_rate, channels)));
                    // Keep stream alive until stop signal or sender dropped.
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                }
            }
        })
        .context("Failed to spawn CPAL audio host thread")?;

    let (sample_rate, channels) = init_rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| anyhow!("Timed out initializing audio output device"))??;

    let ring = ring_holder
        .lock()
        .ok()
        .and_then(|mut g| g.take())
        .ok_or_else(|| anyhow!("Audio ring buffer unavailable"))?;
    let max_samples = (sample_rate as usize) * channels * 2 / 5;

    let ts = format!("{start_sec:.3}");
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-ss",
        &ts,
        "-i",
    ])
    .arg(video_path)
    .args(["-vn", "-sn", "-dn"]);

    if (speed - 1.0).abs() > 0.01 {
        let chain = build_atempo_chain(speed);
        cmd.args(["-af", &chain]);
    }

    cmd.args([
        "-f",
        "f32le",
        "-ac",
        &channels.to_string(),
        "-ar",
        &sample_rate.to_string(),
        "pipe:1",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd.spawn().context("Failed to spawn FFmpeg audio stream")?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("Failed to capture FFmpeg audio stdout"))?;
    let child_arc = Arc::new(Mutex::new(Some(child)));

    let ring_writer = Arc::clone(&ring);
    let stop_writer = Arc::clone(&stop_flag);
    thread::Builder::new()
        .name("luna-audio-stream".to_string())
        .spawn(move || {
            let mut raw = [0u8; 8192];
            loop {
                if stop_writer.load(Ordering::Relaxed) {
                    break;
                }
                let n = match stdout.read(&mut raw) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(_) => break,
                };
                let usable = n - (n % 4);
                let sample_count = usable / 4;
                if sample_count == 0 {
                    continue;
                }

                // Backpressure so FFmpeg stays close to real-time playback.
                loop {
                    if stop_writer.load(Ordering::Relaxed) {
                        return;
                    }
                    let current_len = ring_writer.lock().map(|g| g.len()).unwrap_or(0);
                    if current_len + sample_count <= max_samples {
                        break;
                    }
                    thread::sleep(Duration::from_millis(8));
                }

                if let Ok(mut guard) = ring_writer.lock() {
                    for chunk in raw[..usable].chunks_exact(4) {
                        let sample = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                        guard.push_back(sample);
                    }
                }
            }
        })
        .context("Failed to spawn audio stream reader thread")?;

    Ok(AudioEngine {
        stop_tx: Some(stop_tx),
        sample_rate,
        played_frames,
        audio_started,
        child: child_arc,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_typed_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    ring: Arc<Mutex<VecDeque<f32>>>,
    played_frames: Arc<AtomicU64>,
    audio_started: Arc<AtomicBool>,
    channels: usize,
    convert: fn(f32) -> T,
    err_fn: fn(cpal::StreamError),
) -> Result<Stream>
where
    T: cpal::SizedSample + Send + 'static,
{
    let ch = channels.max(1);
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut got_audio = false;
            if let Ok(mut guard) = ring.lock() {
                for slot in data.iter_mut() {
                    if let Some(sample) = guard.pop_front() {
                        *slot = convert(sample);
                        got_audio = true;
                    } else {
                        *slot = convert(0.0);
                    }
                }
            } else {
                for slot in data.iter_mut() {
                    *slot = convert(0.0);
                }
            }

            if got_audio {
                audio_started.store(true, Ordering::Relaxed);
                let frames = (data.len() / ch) as u64;
                played_frames.fetch_add(frames, Ordering::Relaxed);
            }
        },
        err_fn,
        None,
    )?;
    Ok(stream)
}

fn read_exact_or_stop(reader: &mut impl Read, mut buf: &mut [u8], stop: &AtomicBool) -> Result<()> {
    while !buf.is_empty() {
        if stop.load(Ordering::Relaxed) {
            return Err(anyhow!("stopped"));
        }
        match reader.read(buf) {
            Ok(0) => return Err(anyhow!("eof")),
            Ok(n) => {
                let tmp = buf;
                buf = &mut tmp[n..];
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn kill_child(child_arc: &Arc<Mutex<Option<Child>>>) {
    if let Ok(mut guard) = child_arc.lock() {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_even_preview_dimensions() {
        assert_eq!(compute_preview_size(1080, 1920, 720), (404, 720));
        assert_eq!(compute_preview_size(1920, 1080, 720), (720, 404));
        assert_eq!(compute_preview_size(480, 640, 720), (480, 640));
    }

    #[test]
    fn builds_valid_atempo_chains() {
        assert_eq!(build_atempo_chain(1.5), "atempo=1.5000");
        assert_eq!(build_atempo_chain(4.0), "atempo=2.0,atempo=2.0000");
        assert_eq!(build_atempo_chain(0.25), "atempo=0.5,atempo=0.5000");
    }
}
