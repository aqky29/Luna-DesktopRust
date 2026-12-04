use luna_core::{StudioSegment, SubtitleCue};

/// Samples a segment's 2D speed curve at normalized position `u` in `[0.0, 1.0]`.
pub fn sample_curve_speed(points: &[f64], positions: &[f64], u: f64) -> f64 {
    if points.is_empty() {
        return 1.0;
    }
    let clamped_u = u.clamp(0.0, 1.0);
    if points.len() == 1 {
        return points[0].clamp(0.25, 4.0);
    }

    let default_pos: Vec<f64> = (0..points.len())
        .map(|i| i as f64 / (points.len() - 1) as f64)
        .collect();
    let xs: &[f64] = if positions.len() == points.len() {
        positions
    } else {
        &default_pos
    };

    for i in 0..points.len() - 1 {
        let x0 = xs[i];
        let x1 = xs[i + 1];
        if clamped_u >= x0 && clamped_u <= x1 {
            let span = (x1 - x0).max(1e-6);
            let t = ((clamped_u - x0) / span).clamp(0.0, 1.0);
            let y = points[i] + (points[i + 1] - points[i]) * t;
            return y.clamp(0.25, 4.0);
        }
    }

    points.last().copied().unwrap_or(1.0).clamp(0.25, 4.0)
}

/// Computes the effective playback duration of a timeline segment taking normal speed
/// or piecewise speed curves into account.
pub fn segment_output_duration(seg: &StudioSegment) -> f64 {
    let source_dur = (seg.end - seg.start).max(0.0);
    if source_dur <= 0.0 {
        return 0.0;
    }
    if seg.speed_mode == "curve" && seg.curve_points.len() >= 2 {
        const STEPS: usize = 16;
        let dt = source_dur / STEPS as f64;
        let mut total = 0.0;
        for i in 0..STEPS {
            let u = (i as f64 + 0.5) / STEPS as f64;
            let spd = sample_curve_speed(&seg.curve_points, &seg.curve_positions, u);
            total += dt / spd;
        }
        total
    } else {
        let spd = if seg.speed > 0.0 {
            seg.speed.clamp(0.25, 4.0)
        } else {
            1.0
        };
        source_dur / spd
    }
}

pub fn total_timeline_duration(segments: &[StudioSegment], fallback_dur: f64) -> f64 {
    if segments.is_empty() {
        return fallback_dur.max(0.0);
    }
    segments.iter().map(segment_output_duration).sum::<f64>().max(0.1)
}

/// Splits the segment containing `source_time` into two contiguous segments.
pub fn split_segment_at(segments: &mut Vec<StudioSegment>, source_time: f64) -> bool {
    const MIN_SEG_DUR: f64 = 0.25;
    let Some(idx) = segments.iter().position(|s| {
        source_time > s.start + MIN_SEG_DUR && source_time < s.end - MIN_SEG_DUR
    }) else {
        return false;
    };

    let original = segments[idx].clone();
    let mut left = original.clone();
    left.end = (source_time * 1000.0).round() / 1000.0;
    let mut right = original;
    right.start = left.end;

    segments[idx] = left;
    segments.insert(idx + 1, right);
    true
}

/// Finds the active subtitle cue text for the given playback timestamp.
pub fn active_cue_at(cues: &[SubtitleCue], time_sec: f64) -> Option<&SubtitleCue> {
    cues.iter()
        .find(|c| time_sec >= c.start && time_sec <= c.end && !c.text.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_speed_curve_duration_accurately() {
        let seg = StudioSegment {
            start: 0.0,
            end: 10.0,
            speed: 2.0,
            speed_mode: "normal".to_string(),
            ..Default::default()
        };
        assert!((segment_output_duration(&seg) - 5.0).abs() < 1e-6);

        let curve_seg = StudioSegment {
            start: 0.0,
            end: 10.0,
            speed: 1.0,
            speed_mode: "curve".to_string(),
            curve_points: vec![2.0, 2.0, 2.0],
            curve_positions: vec![0.0, 0.5, 1.0],
            ..Default::default()
        };
        assert!((segment_output_duration(&curve_seg) - 5.0).abs() < 1e-4);
    }

    #[test]
    fn splits_segment_cleanly() {
        let mut segs = vec![StudioSegment {
            start: 0.0,
            end: 10.0,
            speed: 1.0,
            ..Default::default()
        }];
        assert!(split_segment_at(&mut segs, 4.5));
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].end, 4.5);
        assert_eq!(segs[1].start, 4.5);
        assert!(!split_segment_at(&mut segs, 0.05));
    }
}
