//! Monitor zoom (#33): a free zoom of the monitor picture, 10-100 % of Fit.
//! The value lives in `EditorState.monitor-zoom`; nothing here is saved or
//! changed automatically.

pub(crate) const MIN_ZOOM: f32 = 0.1;
pub(crate) const MAX_ZOOM: f32 = 1.0;

/// Keeps a zoom inside 10-100 % of Fit (NaN becomes Fit).
pub(crate) fn clamp_zoom(z: f32) -> f32 {
    if z.is_nan() {
        MAX_ZOOM
    } else {
        z.clamp(MIN_ZOOM, MAX_ZOOM)
    }
}

/// Alt/Option + wheel: `z * 1.0025^delta_px`, clamped (the timeline's curve).
pub(crate) fn wheel_zoom(z: f32, delta_px: f32) -> f32 {
    clamp_zoom(z * 1.0025_f32.powf(delta_px))
}

/// The readout next to the slider, e.g. "25 %".
pub(crate) fn percent_label(z: f32) -> String {
    format!("{} %", (clamp_zoom(z) * 100.0).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_to_ten_and_hundred_percent() {
        assert_eq!(clamp_zoom(0.05), 0.1);
        assert_eq!(clamp_zoom(2.0), 1.0);
        assert_eq!(clamp_zoom(0.4), 0.4);
        assert_eq!(clamp_zoom(f32::NAN), 1.0);
    }

    #[test]
    fn wheel_is_monotonic_symmetric_and_clamped() {
        let z = 0.5;
        assert!(wheel_zoom(z, 60.0) > z);
        assert!(wheel_zoom(z, -60.0) < z);
        assert!(wheel_zoom(z, 40.0) < wheel_zoom(z, 80.0));
        let back = wheel_zoom(wheel_zoom(z, 70.0), -70.0);
        assert!((back - z).abs() < 1e-5, "{back}");
        assert_eq!(wheel_zoom(0.95, 10_000.0), 1.0);
        assert_eq!(wheel_zoom(0.15, -10_000.0), 0.1);
        assert_eq!(wheel_zoom(0.5, 0.0), 0.5);
    }

    #[test]
    fn the_label_is_a_rounded_percent() {
        assert_eq!(percent_label(0.25), "25 %");
        assert_eq!(percent_label(1.0), "100 %");
        assert_eq!(percent_label(0.104), "10 %");
        assert_eq!(percent_label(0.0), "10 %");
    }
}
