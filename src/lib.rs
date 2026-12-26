//! Farbkonvertierer – color-faithful RGB → CMYK conversion with ICC profiles,
//! OKLab/OKLCh gamut mapping, colorimetric GCR optimization and a 3D LUT.

// Deliberate style choices: matrix constants in f32 precision, readable
// settings initialization in tests/benchmarks, indexed loops in color math.
#![allow(
    clippy::excessive_precision,
    clippy::field_reassign_with_default,
    clippy::needless_range_loop,
    clippy::collapsible_if,
    clippy::too_many_arguments
)]

pub mod benchmark;
pub mod cli;
pub mod color;
pub mod convert;
pub mod export;
pub mod gui;
pub mod image_io;
pub mod lut;
pub mod metrics;
pub mod pdf;
pub mod preview;
pub mod profiles;
pub mod settings;
pub mod templates;
pub mod tiff;
