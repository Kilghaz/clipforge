//! Free transform of a photo clip (ADR-0021).
//!
//! A [`Transform`] frames a photo freely on top of its fit: zoom, offset,
//! a turn by any angle and a crop from each edge. All values are integer
//! fixed point so a clip stays `Eq + Hash` and project files are exact.
//!
//! Units: [`TRANSFORM_ONE`] (10 000) is 100 % for zoom, the whole frame width
//! or height for the offset and the whole picture width or height for the
//! crop. The angle is in 1/100 degree, clockwise.
//!
//! Order of application: crop (in picture space), zoom about the picture
//! centre, turn about the picture centre, offset. The Ken Burns movement
//! comes on top. The identity transform is the plain fit.

use serde::{Deserialize, Serialize};

/// Fixed-point unit: 10 000 = 100 % (zoom), the whole frame width / height
/// (offset) or the whole picture width / height (crop).
pub const TRANSFORM_ONE: i32 = 10_000;

/// Crop from each edge of the picture as shown (after the clip's and the
/// library's quarter turns), in 1/10 000 of the picture's width (left, right)
/// or height (top, bottom).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Crop {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

/// Free framing of a photo clip on top of its fit (ADR-0021). Identity =
/// the plain fit. Applied in this order: crop (picture space), zoom about the
/// picture centre, turn about the picture centre, offset; Ken Burns on top.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// Zoom in 1/10 000; 10 000 = 100 % = the chosen fit.
    pub zoom: u32,
    /// Picture centre offset from where the fit puts it, 1/10 000 of the
    /// frame width (x, + = right) and height (y, + = down).
    pub x: i32,
    pub y: i32,
    /// Clockwise turn in 1/100 degree, on top of the quarter turns.
    pub angle: i32,
    pub crop: Crop,
}

impl Default for Transform {
    fn default() -> Self {
        Transform::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        zoom: 10_000,
        x: 0,
        y: 0,
        angle: 0,
        crop: Crop {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
    };
    pub const ZOOM_MIN: u32 = 1_000; // 10 %
    pub const ZOOM_MAX: u32 = 100_000; // 1000 %
    pub const OFFSET_MAX: i32 = 20_000; // ±200 % of the frame
    pub const ANGLE_MAX: i32 = 18_000; // ±180°
    /// Each crop edge and each opposite pair (left+right, top+bottom) at most
    /// 95 %: at least 5 % of the picture stays.
    pub const CROP_MAX: u16 = 9_500;

    /// Is this the plain fit?
    #[must_use]
    pub fn is_identity(&self) -> bool {
        *self == Transform::IDENTITY
    }

    /// Every field in range: zoom clamped, offsets clamped, angle wrapped
    /// into -18_000..=18_000 (e.g. 18_100 becomes -17_900), crop edges clamped
    /// to `CROP_MAX` and each pair reduced (the right / bottom edge gives way)
    /// so the pair sum is at most `CROP_MAX`.
    #[must_use]
    pub fn clamped(self) -> Transform {
        let turn = 2 * i64::from(Self::ANGLE_MAX);
        let mut angle = i64::from(self.angle).rem_euclid(turn);
        if angle > i64::from(Self::ANGLE_MAX) {
            angle -= turn;
        }
        let edge = |v: u16| v.min(Self::CROP_MAX);
        let (left, top) = (edge(self.crop.left), edge(self.crop.top));
        Transform {
            zoom: self.zoom.clamp(Self::ZOOM_MIN, Self::ZOOM_MAX),
            x: self.x.clamp(-Self::OFFSET_MAX, Self::OFFSET_MAX),
            y: self.y.clamp(-Self::OFFSET_MAX, Self::OFFSET_MAX),
            // In range by the wrap above.
            angle: i32::try_from(angle).unwrap_or(0),
            crop: Crop {
                left,
                top,
                right: edge(self.crop.right).min(Self::CROP_MAX - left),
                bottom: edge(self.crop.bottom).min(Self::CROP_MAX - top),
            },
        }
    }

    /// All fields in the ranges above.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let c = &self.crop;
        (Self::ZOOM_MIN..=Self::ZOOM_MAX).contains(&self.zoom)
            && (-Self::OFFSET_MAX..=Self::OFFSET_MAX).contains(&self.x)
            && (-Self::OFFSET_MAX..=Self::OFFSET_MAX).contains(&self.y)
            && (-Self::ANGLE_MAX..=Self::ANGLE_MAX).contains(&self.angle)
            && [c.left, c.top, c.right, c.bottom]
                .iter()
                .all(|&e| e <= Self::CROP_MAX)
            && c.left + c.right <= Self::CROP_MAX
            && c.top + c.bottom <= Self::CROP_MAX
    }

    /// Zoom as a factor (1.0 = 100 %).
    #[must_use]
    pub fn zoom_factor(&self) -> f64 {
        f64::from(self.zoom) / f64::from(TRANSFORM_ONE)
    }

    /// Angle in radians, clockwise.
    #[must_use]
    pub fn radians(&self) -> f64 {
        (f64::from(self.angle) / 100.0).to_radians()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::MediaId;
    use crate::project::Clip;
    use crate::time::Ticks;

    fn crop(left: u16, top: u16, right: u16, bottom: u16) -> Crop {
        Crop {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn default_is_identity() {
        assert_eq!(Transform::default(), Transform::IDENTITY);
        assert!(Transform::default().is_identity());
        let t = Transform {
            angle: 1,
            ..Transform::IDENTITY
        };
        assert!(!t.is_identity());
    }

    #[test]
    fn clamped_brings_every_field_into_range() {
        let c = |t: Transform| t.clamped();
        let id = Transform::IDENTITY;
        assert_eq!(c(Transform { zoom: 0, ..id }).zoom, 1_000);
        assert_eq!(
            c(Transform {
                zoom: 200_000,
                ..id
            })
            .zoom,
            100_000
        );
        assert_eq!(c(Transform { x: 30_000, ..id }).x, 20_000);
        assert_eq!(c(Transform { y: -30_000, ..id }).y, -20_000);
        assert_eq!(
            c(Transform {
                angle: 18_100,
                ..id
            })
            .angle,
            -17_900
        );
        assert_eq!(
            c(Transform {
                angle: -18_100,
                ..id
            })
            .angle,
            17_900
        );
        assert_eq!(
            c(Transform {
                angle: 36_000,
                ..id
            })
            .angle,
            0
        );
        assert!(
            c(Transform {
                angle: i32::MIN,
                ..id
            })
            .is_valid()
        );
        let t = c(Transform {
            crop: crop(9_000, 9_900, 2_000, 9_000),
            ..id
        });
        assert_eq!(t.crop, crop(9_000, 9_500, 500, 0));
        assert!(t.is_valid());
    }

    #[test]
    fn is_valid_matches_the_ranges() {
        let id = Transform::IDENTITY;
        assert!(id.is_valid());
        // i32::MIN must not overflow `abs()` and must be rejected.
        assert!(!Transform { x: i32::MIN, ..id }.is_valid());
        assert!(!Transform { y: i32::MIN, ..id }.is_valid());
        assert!(
            !Transform {
                angle: i32::MIN,
                ..id
            }
            .is_valid()
        );
        assert!(!Transform { x: i32::MAX, ..id }.is_valid());
        for (t, ok) in [
            (Transform { zoom: 1_000, ..id }, true),
            (Transform { zoom: 999, ..id }, false),
            (
                Transform {
                    zoom: 100_000,
                    ..id
                },
                true,
            ),
            (
                Transform {
                    zoom: 100_001,
                    ..id
                },
                false,
            ),
            (Transform { x: 20_000, ..id }, true),
            (Transform { x: -20_001, ..id }, false),
            (Transform { y: 20_001, ..id }, false),
            (Transform { y: -20_000, ..id }, true),
            (
                Transform {
                    angle: 18_000,
                    ..id
                },
                true,
            ),
            (
                Transform {
                    angle: -18_000,
                    ..id
                },
                true,
            ),
            (
                Transform {
                    angle: 18_001,
                    ..id
                },
                false,
            ),
            (
                Transform {
                    crop: crop(9_500, 0, 0, 0),
                    ..id
                },
                true,
            ),
            (
                Transform {
                    crop: crop(9_501, 0, 0, 0),
                    ..id
                },
                false,
            ),
            (
                Transform {
                    crop: crop(9_000, 0, 500, 0),
                    ..id
                },
                true,
            ),
            (
                Transform {
                    crop: crop(9_000, 0, 501, 0),
                    ..id
                },
                false,
            ),
            (
                Transform {
                    crop: crop(0, 9_000, 0, 501),
                    ..id
                },
                false,
            ),
        ] {
            assert_eq!(t.is_valid(), ok, "{t:?}");
        }
    }

    #[test]
    fn zoom_factor_and_radians() {
        let t = Transform {
            zoom: 25_000,
            angle: 9_000,
            ..Transform::IDENTITY
        };
        assert!((t.zoom_factor() - 2.5).abs() < 1e-12);
        assert!((t.radians() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    }

    #[test]
    fn identity_is_not_written() {
        let c = Clip::photo(MediaId::new(), Ticks::SECOND);
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("\"transform\""), "{json}");
    }

    #[test]
    fn missing_transform_loads_as_identity() {
        let c = Clip::photo(MediaId::new(), Ticks::SECOND);
        let mut v = serde_json::to_value(&c).unwrap();
        v.as_object_mut().unwrap().remove("transform");
        let back: Clip = serde_json::from_value(v).unwrap();
        assert_eq!(back.transform, Transform::IDENTITY);
    }

    #[test]
    fn partial_transform_fills_the_rest() {
        let t: Transform = serde_json::from_str(r#"{"zoom":20000}"#).unwrap();
        assert_eq!(
            t,
            Transform {
                zoom: 20_000,
                ..Transform::IDENTITY
            }
        );
        assert_eq!((t.x, t.y, t.angle, t.crop), (0, 0, 0, Crop::default()));
    }

    #[test]
    fn transform_round_trips() {
        let mut c = Clip::photo(MediaId::new(), Ticks::SECOND);
        c.transform = Transform {
            zoom: 25_000,
            x: -1_234,
            y: 777,
            angle: -4_500,
            crop: crop(100, 200, 300, 400),
        };
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains("\"transform\""));
        let back: Clip = serde_json::from_str(&json).unwrap();
        assert_eq!(back, c);
    }
}
