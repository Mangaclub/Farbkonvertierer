//! Farbkonvertierer – farbtreue RGB→CMYK-Konvertierung mit ICC-Profilen,
//! OKLab/OKLCh-Gamut-Mapping, farbmetrischer GCR-Optimierung und 3D-LUT.

// Bewusste Stilentscheidungen: Matrixkonstanten in f32-Präzision, gut lesbare
// Settings-Initialisierung in Tests/Benchmarks, Indexschleifen in Farbmathematik.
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
pub mod preview;
pub mod profiles;
pub mod settings;
pub mod tiff;
