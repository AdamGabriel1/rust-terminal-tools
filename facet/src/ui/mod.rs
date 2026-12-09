//! UI components. These live above the [`crate::dashboard`] contract: they
//! are free to use `ratatui` types directly because they are not part of the
//! plugin surface.

pub mod command_palette;
pub mod filetree;
pub mod layout;
pub mod statusbar;
