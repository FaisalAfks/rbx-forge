//! forge assets (docs/assets/): lists every Roblox asset referenced in a place (through Studio's link) or in the
//! synced trees on disk (`--from-disk`, plus `--scripts`), read-only (decision 0009).

pub mod scan;
pub mod tool;

pub use tool::ASSETS;
