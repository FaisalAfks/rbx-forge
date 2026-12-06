//! forge ui (docs/ui/): captures any ScreenGui or GuiObject from a linked Studio at a chosen screen size as
//! a cropped PNG (decision 0016). `UI` is the tool as the binary, `forge mcp` and the plugin list it.

pub mod settings;
pub mod shot;
pub mod tool;

pub use tool::UI;
