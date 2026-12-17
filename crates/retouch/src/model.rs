//! The MI-GAN ONNX pipeline run by `tract` (pure Rust, ADR-0024).

use std::path::Path;

use tract_onnx::prelude::*;

use crate::{Inpainter, Mask, Picture, RetouchError};

/// Side length the pipeline is fed with.
const SIZE: u32 = 512;

type Plan = Arc<TypedRunnableModel>;

pub(crate) struct Migan {
    plan: Plan,
}

fn err(e: impl std::fmt::Display) -> RetouchError {
    RetouchError::Model(format!("{e:#}"))
}

impl Migan {
    pub(crate) fn load(path: &Path) -> Result<Self, RetouchError> {
        let s = SIZE as usize;
        let plan = tract_onnx::onnx()
            .model_for_path(path)
            .map_err(err)?
            .with_input_fact(0, u8::fact([1, 3, s, s]).into())
            .map_err(err)?
            .with_input_fact(1, u8::fact([1, 1, s, s]).into())
            .map_err(err)?
            .into_optimized()
            .map_err(err)?
            .into_runnable()
            .map_err(err)?;
        Ok(Self { plan })
    }
}

impl Inpainter for Migan {
    fn size(&self) -> u32 {
        SIZE
    }

    fn inpaint(&self, image: &Picture, mask: &Mask) -> Result<Picture, RetouchError> {
        let s = SIZE as usize;
        if image.width != SIZE || image.height != SIZE || mask.width != SIZE || mask.height != SIZE
        {
            return Err(RetouchError::SizeMismatch);
        }
        let img = tract_ndarray::Array4::from_shape_fn((1, 3, s, s), |(_, c, y, x)| {
            image.rgba[(y * s + x) * 4 + c]
        });
        // The pipeline wants 255 where the picture is known, 0 where to fill.
        let msk = tract_ndarray::Array4::from_shape_fn((1, 1, s, s), |(_, _, y, x)| {
            if mask.data[y * s + x] > 0 { 0u8 } else { 255u8 }
        });
        let out = self
            .plan
            .run(tvec!(Tensor::from(img).into(), Tensor::from(msk).into()))
            .map_err(err)?;
        let view = out[0].to_plain_array_view::<u8>().map_err(err)?;
        if view.shape() != [1, 3, s, s] {
            return Err(err(format!("unexpected output shape {:?}", view.shape())));
        }
        let mut rgba = vec![255u8; s * s * 4];
        for y in 0..s {
            for x in 0..s {
                for c in 0..3 {
                    rgba[(y * s + x) * 4 + c] = view[[0, c, y, x]];
                }
            }
        }
        Ok(Picture {
            width: SIZE,
            height: SIZE,
            rgba,
        })
    }
}
