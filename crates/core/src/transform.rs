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

/// Axis-aligned rectangle (frame pixels, card pixels or fractions).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    /// Centre of the rectangle.
    #[must_use]
    pub fn centre(&self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    fn centred_at(c: (f64, f64), width: f64, height: f64) -> Area {
        Area {
            x: c.0 - width / 2.0,
            y: c.1 - height / 2.0,
            width,
            height,
        }
    }
}

/// Where a transformed picture lands: the visible (cropped) part of the
/// picture as an axis-aligned rectangle, turned clockwise by `rotation`
/// about its own centre.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Placement {
    /// The visible part before turning, in the units of `base`.
    pub dst: Area,
    /// The same part as fractions of the picture as shown (after quarter
    /// turns): x, y, width, height in 0..=1. Identity: (0, 0, 1, 1).
    pub src: Area,
    /// Clockwise, radians, about the centre of `dst`.
    pub rotation: f64,
}

impl Placement {
    /// The four corners of `dst` after turning: top-left, top-right,
    /// bottom-right, bottom-left (of the unturned rectangle).
    #[must_use]
    pub fn corners(&self) -> [(f64, f64); 4] {
        let (cx, cy) = self.dst.centre();
        let (sin, cos) = self.rotation.sin_cos();
        let (hw, hh) = (self.dst.width / 2.0, self.dst.height / 2.0);
        [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)]
            .map(|(dx, dy)| (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos))
    }
}

impl Transform {
    /// Places the picture. `base` is where the fit puts the whole picture;
    /// `frame` is the frame width and height in the same units. Identity
    /// returns `base` unchanged (bit-exact), so renderers can switch paths.
    #[must_use]
    pub fn place(&self, base: Area, frame: (f64, f64)) -> Placement {
        if self.is_identity() {
            return Placement {
                dst: base,
                src: Area {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
                rotation: 0.0,
            };
        }
        let t = self.clamped();
        let s = t.zoom_factor();
        let (bx, by) = base.centre();
        let one = f64::from(TRANSFORM_ONE);
        let c = (
            bx + f64::from(t.x) / one * frame.0,
            by + f64::from(t.y) / one * frame.1,
        );
        let (pw, ph) = (base.width * s, base.height * s);
        let (px, py) = (c.0 - pw / 2.0, c.1 - ph / 2.0);
        let l = f64::from(t.crop.left) / one;
        let tp = f64::from(t.crop.top) / one;
        let r = f64::from(t.crop.right) / one;
        let b = f64::from(t.crop.bottom) / one;
        let src = Area {
            x: l,
            y: tp,
            width: 1.0 - l - r,
            height: 1.0 - tp - b,
        };
        let q = Area {
            x: px + l * pw,
            y: py + tp * ph,
            width: pw * src.width,
            height: ph * src.height,
        };
        let theta = t.radians();
        let (sin, cos) = theta.sin_cos();
        let (qx, qy) = q.centre();
        let (dx, dy) = (qx - c.0, qy - c.1);
        let turned = (c.0 + dx * cos - dy * sin, c.1 + dx * sin + dy * cos);
        Placement {
            dst: Area::centred_at(turned, q.width, q.height),
            src,
            rotation: theta,
        }
    }
}

/// Ken Burns on top: `camera` = `Motion::camera(progress)` = (zoom, cx, cy).
/// The centre m of `p.dst` moves to F + z*(m - F) + (-cx*z*base.width,
/// -cy*z*base.height) with F the frame centre; width and height scale by z;
/// `src` and `rotation` stay. Identical to `RectF::zoomed` for the identity
/// transform.
#[must_use]
pub fn with_camera(
    p: Placement,
    camera: (f64, f64, f64),
    base: Area,
    frame: (f64, f64),
) -> Placement {
    let (z, cx, cy) = camera;
    let (fx, fy) = (frame.0 / 2.0, frame.1 / 2.0);
    Placement {
        dst: Area {
            x: fx + (p.dst.x - fx) * z + (-cx * z * base.width),
            y: fy + (p.dst.y - fy) * z + (-cy * z * base.height),
            width: p.dst.width * z,
            height: p.dst.height * z,
        },
        ..p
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

#[cfg(test)]
mod placement_tests {
    use super::*;
    use proptest::prelude::*;

    const BASE: Area = Area {
        x: -10.0,
        y: 0.0,
        width: 1940.0,
        height: 1080.0,
    };
    const FRAME: (f64, f64) = (1920.0, 1080.0);

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    fn place(t: Transform) -> Placement {
        t.place(BASE, FRAME)
    }

    #[test]
    fn identity_places_the_picture_where_the_fit_does() {
        let p = place(Transform::IDENTITY);
        assert_eq!(p.dst, BASE);
        assert_eq!(
            p.src,
            Area {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0
            }
        );
        assert_eq!(p.rotation.to_bits(), 0.0f64.to_bits());
    }

    #[test]
    fn zoom_scales_about_the_picture_centre() {
        let p = place(Transform {
            zoom: 20_000,
            ..Transform::IDENTITY
        });
        assert!(close(p.dst.width, 3880.0) && close(p.dst.height, 2160.0));
        let (cx, cy) = p.dst.centre();
        let (bx, by) = BASE.centre();
        assert!(close(cx, bx) && close(cy, by));
    }

    #[test]
    fn offset_moves_by_frame_fractions() {
        let p = place(Transform {
            x: 1_000,
            y: -2_000,
            ..Transform::IDENTITY
        });
        assert!(close(p.dst.x, BASE.x + 192.0));
        assert!(close(p.dst.y, BASE.y - 216.0));
        assert!(close(p.dst.width, BASE.width));
    }

    #[test]
    fn crop_keeps_the_visible_part_in_place() {
        let p = place(Transform {
            crop: Crop {
                left: 2_500,
                top: 1_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        });
        assert!(close(p.dst.x, BASE.x + 0.25 * 1940.0));
        assert!(close(p.dst.width, 0.75 * 1940.0));
        assert!(close(p.dst.y, BASE.y + 0.1 * 1080.0));
        assert!(close(p.dst.height, 0.9 * 1080.0));
        assert_eq!((p.src.x, p.src.y), (0.25, 0.1));
        assert!(close(p.src.width, 0.75) && close(p.src.height, 0.9));
    }

    #[test]
    fn crop_and_zoom_combine() {
        let p = place(Transform {
            zoom: 20_000,
            crop: Crop {
                left: 1_000,
                right: 2_000,
                top: 500,
                bottom: 500,
            },
            ..Transform::IDENTITY
        });
        assert!(close(p.dst.width, 1940.0 * 2.0 * 0.7));
        assert!(close(p.dst.height, 1080.0 * 2.0 * 0.9));
    }

    #[test]
    fn quarter_turn_moves_a_cropped_part_around_the_picture_centre() {
        let p = place(Transform {
            angle: 9_000,
            crop: Crop {
                left: 5_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        });
        let (bx, by) = BASE.centre();
        let (qx, qy) = p.dst.centre();
        // The visible part was right of the centre, now it is below it.
        assert!(close(qx, bx) && qy > by);
        assert!(close(qy - by, 0.25 * 1940.0));
        assert!(close(p.rotation, std::f64::consts::FRAC_PI_2));
    }

    #[test]
    fn half_turn_mirrors_the_part_through_the_centre() {
        let p = place(Transform {
            angle: 18_000,
            crop: Crop {
                left: 5_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        });
        let (bx, by) = BASE.centre();
        let (qx, qy) = p.dst.centre();
        assert!(close(qx, bx - 0.25 * 1940.0) && close(qy, by));
    }

    #[test]
    fn corners_of_an_unturned_placement_are_the_rectangle() {
        let p = place(Transform::IDENTITY);
        assert_eq!(
            p.corners(),
            [
                (-10.0, 0.0),
                (1930.0, 0.0),
                (1930.0, 1080.0),
                (-10.0, 1080.0)
            ]
        );
    }

    #[test]
    fn corners_turn_with_the_rotation() {
        let p = Placement {
            dst: Area {
                x: -2.0,
                y: -1.0,
                width: 4.0,
                height: 2.0,
            },
            src: Area {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            rotation: std::f64::consts::FRAC_PI_2,
        };
        let c = p.corners();
        // Top-left (-2, -1) turns clockwise 90 degrees to (1, -2): top right.
        assert!(close(c[0].0, 1.0) && close(c[0].1, -2.0));
        assert!(close(c[1].0, 1.0) && close(c[1].1, 2.0));
    }

    #[test]
    fn camera_on_identity_matches_the_old_zoomed_rectangle() {
        let (z, cx, cy) = (1.15, 0.05, -0.02);
        let p = with_camera(place(Transform::IDENTITY), (z, cx, cy), BASE, FRAME);
        // RectF::zoomed(z, -cx*z*w, -cy*z*h, w, h) written out.
        let (fx, fy) = (960.0, 540.0);
        let ex = fx + (BASE.x - fx) * z - cx * z * BASE.width;
        let ey = fy + (BASE.y - fy) * z - cy * z * BASE.height;
        assert_eq!((p.dst.x, p.dst.y), (ex, ey));
        assert_eq!(
            (p.dst.width, p.dst.height),
            (BASE.width * z, BASE.height * z)
        );
    }

    #[test]
    fn camera_keeps_src_and_rotation() {
        let before = place(Transform {
            angle: 2_000,
            crop: Crop {
                left: 1_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        });
        let after = with_camera(before, (1.3, 0.1, 0.1), BASE, FRAME);
        assert_eq!(after.src, before.src);
        assert_eq!(after.rotation, before.rotation);
    }

    #[test]
    fn invalid_input_is_clamped_before_placing() {
        let p = place(Transform {
            zoom: 0,
            crop: Crop {
                left: 6_000,
                right: 6_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        });
        assert!(p.src.width > 0.0 && p.src.height > 0.0);
        assert!(p.dst.width > 0.0 && p.dst.height > 0.0);
    }

    #[test]
    fn camera_on_a_moved_and_turned_placement_moves_its_centre() {
        let p = place(Transform {
            x: 1_000,
            angle: 3_000,
            crop: Crop {
                left: 2_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        });
        let (z, cx, cy) = (1.2, 0.03, -0.04);
        let q = with_camera(p, (z, cx, cy), BASE, FRAME);
        let (mx, my) = p.dst.centre();
        let ex = 960.0 + z * (mx - 960.0) - cx * z * BASE.width;
        let ey = 540.0 + z * (my - 540.0) - cy * z * BASE.height;
        let (qx, qy) = q.dst.centre();
        assert!(close(qx, ex) && close(qy, ey));
        assert!(close(q.dst.width, p.dst.width * z));
    }

    #[test]
    fn plus_and_minus_half_turn_agree() {
        let t = |angle| Transform {
            angle,
            crop: Crop {
                left: 3_000,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        };
        let (a, b) = (place(t(-18_000)), place(t(18_000)));
        assert!(close(a.dst.x, b.dst.x) && close(a.dst.y, b.dst.y));
        assert!(close(b.rotation - a.rotation, std::f64::consts::TAU));
    }

    #[test]
    fn crop_at_the_pair_limit_leaves_the_far_edge() {
        let p = place(Transform {
            crop: Crop {
                left: 9_500,
                ..Crop::default()
            },
            ..Transform::IDENTITY
        });
        assert!(close(p.src.width, 0.05));
        assert!(close(p.dst.x + p.dst.width, BASE.x + BASE.width));
    }

    #[test]
    fn zoom_limits_scale_the_size() {
        for zoom in [Transform::ZOOM_MIN, Transform::ZOOM_MAX] {
            let p = place(Transform {
                zoom,
                ..Transform::IDENTITY
            });
            let s = f64::from(zoom) / 10_000.0;
            assert!(close(p.dst.width, BASE.width * s));
            let (cx, cy) = p.dst.centre();
            assert!(close(cx, BASE.centre().0) && close(cy, BASE.centre().1));
        }
    }

    proptest! {
        #[test]
        fn place_preserves_size_and_src(
            zoom in 0u32..200_000, x in -30_000i32..30_000, y in -30_000i32..30_000,
            angle in -40_000i32..40_000,
            l in 0u16..12_000, t in 0u16..12_000, r in 0u16..12_000, b in 0u16..12_000,
        ) {
            let tr = Transform { zoom, x, y, angle, crop: Crop { left: l, top: t, right: r, bottom: b } }
                .clamped();
            let p = tr.place(BASE, FRAME);
            let s = tr.zoom_factor();
            prop_assert!((p.dst.width - BASE.width * s * p.src.width).abs() < 1e-6 * (1.0 + p.dst.width));
            prop_assert!((p.dst.height - BASE.height * s * p.src.height).abs() < 1e-6 * (1.0 + p.dst.height));
            prop_assert!(p.src.x >= 0.0 && p.src.y >= 0.0);
            prop_assert!(p.src.x + p.src.width <= 1.0 + 1e-12);
            prop_assert!(p.src.y + p.src.height <= 1.0 + 1e-12);
            prop_assert!(p.src.width > 0.0 && p.src.height > 0.0);
            prop_assert_eq!(p.rotation, tr.radians());
            // Position: the turn keeps the distance of the part from c.
            let one = 10_000.0;
            let (bx, by) = BASE.centre();
            let c = (bx + f64::from(tr.x) / one * FRAME.0, by + f64::from(tr.y) / one * FRAME.1);
            let s = tr.zoom_factor();
            let q = (
                c.0 + (f64::from(tr.crop.left) - f64::from(tr.crop.right)) / one / 2.0 * BASE.width * s,
                c.1 + (f64::from(tr.crop.top) - f64::from(tr.crop.bottom)) / one / 2.0 * BASE.height * s,
            );
            let (dx, dy) = p.dst.centre();
            let tol = 1e-6 * (1.0 + q.0.abs() + q.1.abs() + c.0.abs() + c.1.abs());
            prop_assert!((((dx - c.0).powi(2) + (dy - c.1).powi(2)).sqrt()
                - ((q.0 - c.0).powi(2) + (q.1 - c.1).powi(2)).sqrt()).abs() < tol);
            if tr.angle == 0 {
                prop_assert!((dx - q.0).abs() < tol && (dy - q.1).abs() < tol);
            }
        }
    }
}
