use editor::{EditorSettings, ui_scrollbar_settings_from_raw};
use gpui::Pixels;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use settings::{RegisterSetting, Settings};
use ui::{
    px,
    scrollbars::{ScrollbarVisibility, ShowScrollbar},
};
use workspace::dock::DockPosition;

#[derive(Copy, Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct ScrollbarSettings {
    pub show: Option<ShowScrollbar>,
}

#[derive(Debug, Clone, PartialEq, RegisterSetting)]
pub struct WorktreePanelSettings {
    pub button: bool,
    pub dock: DockPosition,
    pub default_width: Pixels,
    pub starts_open: bool,
    pub scrollbar: ScrollbarSettings,
}

#[derive(Default)]
pub(crate) struct WorktreePanelScrollbarAccessor;

impl ScrollbarVisibility for WorktreePanelScrollbarAccessor {
    fn visibility(&self, cx: &ui::App) -> ShowScrollbar {
        WorktreePanelSettings::get_global(cx)
            .scrollbar
            .show
            .unwrap_or_else(|| EditorSettings::get_global(cx).scrollbar.show)
    }
}

impl Settings for WorktreePanelSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        let worktree_panel = content.worktree_panel.clone().unwrap();
        Self {
            button: worktree_panel.button.unwrap(),
            dock: worktree_panel.dock.unwrap().into(),
            default_width: px(worktree_panel.default_width.unwrap()),
            starts_open: worktree_panel.starts_open.unwrap(),
            scrollbar: ScrollbarSettings {
                show: worktree_panel
                    .scrollbar
                    .unwrap()
                    .show
                    .map(ui_scrollbar_settings_from_raw),
            },
        }
    }
}
