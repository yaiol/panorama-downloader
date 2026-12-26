//! The yaiol UI catalog, Dioxus implementation.
//!
//! One catalog, two implementations: the CSS in `assets/` is the shared contract (copied from the
//! shared catalog, never edited here), and each control below emits the SAME class names and
//! element structure as its JSX twin in the shared catalog. Only the controls this app uses are
//! ported; the rest are `pending` — see the project's CLAUDE.md for the status table.

mod bar_window;
mod filedrop;
mod fld_labelled;
mod header;
mod icons;
mod lvw_editor;
pub mod news;
mod dlg_news;
mod news_loader;
mod markdown_renderer;
mod num;
mod popover;
mod stg_view;
mod stg_backup;

pub use bar_window::UisBarWindow;
pub use filedrop::LbsDropZone;
pub use fld_labelled::UisFldLabelled;
pub use header::UisAppHeader;
pub use icons::{UisIcoBrushCleaning, UisIcoGithub};
pub use lvw_editor::{UisLvwEditor, UisLvwRow, uis_lvw_move};
pub use num::UisNum;
pub use popover::{UisPopAlign, UisPopover};
pub use news_loader::{UisBtnNews, UisBtnUpdate, UisNewsLoader};
pub use stg_view::{UisAppTab, UisStgView};
pub use stg_backup::{UisBackupError, UisStgBackup, file_name, pack, unpack};
