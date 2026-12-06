//! forge lint (docs/lint/): writes a sourcemap from the synced files on disk, runs `luau-lsp analyze` and
//! `selene`, prints unified diagnostics, and pushes or clears them in Studio's Script Analysis window through
//! `ScriptEditorService:RegisterScriptAnalysisCallback` (decision 0009).

pub mod run;
pub mod settings;
pub mod tool;

pub use tool::LINT;
