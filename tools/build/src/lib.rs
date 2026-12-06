//! forge build (docs/build/): turns synced trees and packages on disk into Roblox place (`.rbxl`, `.rbxlx`) or
//! model (`.rbxm`, `.rbxmx`) files with no Studio running, using rbx-dom and the bundled or Studio-exported
//! reflection database (decision 0017).

pub mod dom;
pub mod reflection;
pub mod tool;

pub use tool::BUILD;
