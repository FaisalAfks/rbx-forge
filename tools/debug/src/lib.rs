//! forge debug (docs/debug/): sets and clears breakpoints, waits for stops, inspects threads, stack frames,
//! variables and expressions, and steps or resumes Studio's debugger via `ScriptDebuggerService` (decision 0009).

pub mod commands;
pub mod settings;
pub mod tool;

pub use tool::DEBUG;
