//! os-picker: the OS file and folder picker, a sheet inside the calling window (not a separate
//! process) in os-files' look. One file, many files, a folder, or a name to save under; filters by
//! extension or MIME type with "All files" always offered; places, drives and recent folders; a
//! path field with Tab completion; sorting, type-to-filter, hidden files; the last folder remembered
//! per app and purpose. See [`open`] for how an app uses it.
#[path = "../../os-files/src/fsops.rs"]
#[allow(dead_code)]
mod fsops;
mod i18n;
pub mod model;
pub mod places;
#[cfg(test)]
mod shot;
mod view;

pub use model::{Filter, Mode};
pub use view::{open, Options, Picker, PickerEvent};
