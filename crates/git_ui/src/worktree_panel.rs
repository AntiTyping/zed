use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use collections::HashSet;
use fs::Fs;
use git::repository::Worktree as GitWorktree;
use gpui::{
    Action, App, AsyncWindowContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle, SharedString, Styled,
    Subscription, Task, WeakEntity, Window, actions, div,
};
use project::{
    Project,
    git_store::{GitStoreEvent, RepositoryEvent},
};
use settings::Settings as _;
use ui::{
    Color, Icon, IconButton, IconName, IconSize, Label, LabelCommon as _, LabelSize, ListItem,
    ListItemSpacing, ScrollAxes, Scrollbars, Tooltip, WithScrollbar, prelude::*,
};
use util::paths::PathExt as _;
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};
use zed_actions::{OpenWorktreeInNewWindow, SwitchWorktree};

use crate::{
    worktree_panel_settings::{WorktreePanelScrollbarAccessor, WorktreePanelSettings},
    worktree_service,
};

actions!(
    worktree_panel,
    [
        /// Toggles the worktree panel.
        Toggle,
        /// Toggles focus on the worktree panel.
        ToggleFocus
    ]
);

const WORKTREE_PANEL_KEY: &str = "WorktreePanel";
const REFRESH_DEBOUNCE: Duration = Duration::from_millis(50);

pub fn register(workspace: &mut Workspace) {
    workspace.register_action(|workspace, _: &ToggleFocus, window, cx| {
        workspace.toggle_panel_focus::<WorktreePanel>(window, cx);
    });
    workspace.register_action(|workspace, _: &Toggle, window, cx| {
        if !workspace.toggle_panel_focus::<WorktreePanel>(window, cx) {
            workspace.close_panel::<WorktreePanel>(window, cx);
        }
    });
}

pub struct WorktreePanel {
    project: Entity<Project>,
    workspace: WeakEntity<Workspace>,
    fs: std::sync::Arc<dyn Fs>,
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    worktrees: Vec<GitWorktree>,
    project_worktree_paths: HashSet<PathBuf>,
    loading: bool,
    refresh_task: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl WorktreePanel {
    pub async fn load(
        workspace: WeakEntity<Workspace>,
        mut cx: AsyncWindowContext,
    ) -> Result<Entity<Self>> {
        workspace.update_in(&mut cx, |workspace, window, cx| {
            WorktreePanel::new(workspace, window, cx)
        })
    }

    fn new(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let project = workspace.project().clone();
        let workspace = workspace.weak_handle();
        let git_store = project.read(cx).git_store().clone();
        let panel = cx.new(|cx| {
            let focus_handle = cx.focus_handle();
            let mut panel = Self {
                project: project.clone(),
                workspace: workspace.clone(),
                fs: <dyn Fs>::global(cx),
                focus_handle,
                scroll_handle: ScrollHandle::new(),
                worktrees: Vec::new(),
                project_worktree_paths: HashSet::default(),
                loading: false,
                refresh_task: Task::ready(()),
                _subscriptions: Vec::new(),
            };

            panel._subscriptions.push(cx.subscribe_in(
                &project,
                window,
                |panel: &mut Self, _, event: &project::Event, window, cx| match event {
                    project::Event::ActiveEntryChanged(_)
                    | project::Event::WorktreeAdded(_)
                    | project::Event::WorktreeRemoved(_)
                    | project::Event::WorktreeOrderChanged => {
                        panel.refresh_worktrees(window, cx);
                    }
                    _ => {}
                },
            ));

            panel._subscriptions.push(cx.subscribe_in(
                &git_store,
                window,
                |panel: &mut Self, _, event: &GitStoreEvent, window, cx| match event {
                    GitStoreEvent::RepositoryAdded
                    | GitStoreEvent::RepositoryRemoved(_)
                    | GitStoreEvent::RepositoryUpdated(
                        _,
                        RepositoryEvent::GitWorktreeListChanged,
                        _,
                    ) => {
                        panel.refresh_worktrees(window, cx);
                    }
                    _ => {}
                },
            ));

            panel.refresh_worktrees(window, cx);
            panel
        });

        panel
    }

    fn refresh_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.project.read(cx);
        let Some(repository) = project.active_repository(cx) else {
            self.loading = false;
            self.worktrees.clear();
            self.project_worktree_paths.clear();
            cx.notify();
            return;
        };

        self.project_worktree_paths = project
            .visible_worktrees(cx)
            .map(|worktree| worktree.read(cx).abs_path().to_path_buf())
            .collect();
        self.loading = true;
        cx.notify();

        let worktrees_request = repository.update(cx, |repository, _| repository.worktrees());
        self.refresh_task = cx.spawn_in(window, async move |panel, cx| {
            cx.background_executor().timer(REFRESH_DEBOUNCE).await;
            let worktrees = match worktrees_request.await {
                Ok(Ok(worktrees)) => worktrees
                    .into_iter()
                    .filter(|worktree| !worktree.is_bare)
                    .collect(),
                Ok(Err(error)) => {
                    log::warn!("failed to load git worktrees: {error}");
                    Vec::new()
                }
                Err(_) => Vec::new(),
            };

            panel
                .update(cx, |panel, cx| {
                    panel.worktrees = worktrees;
                    panel.loading = false;
                    cx.notify();
                })
                .ok();
        });
    }

    fn main_worktree_path(&self) -> Option<&std::path::Path> {
        self.worktrees
            .iter()
            .find(|worktree| worktree.is_main)
            .map(|worktree| worktree.path.as_path())
    }

    fn is_current_worktree(&self, worktree: &GitWorktree) -> bool {
        self.project_worktree_paths.contains(&worktree.path)
    }

    fn switch_to_worktree(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(worktree) = self.worktrees.get(index).cloned() else {
            return;
        };
        if self.is_current_worktree(&worktree) {
            return;
        }

        let main_worktree_path = self.main_worktree_path();
        let display_name = worktree.directory_name(main_worktree_path);
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };

        workspace.update(cx, |workspace, cx| {
            let focused_dock = workspace.focused_dock_position(window, cx);
            worktree_service::handle_switch_worktree(
                workspace,
                &SwitchWorktree {
                    path: worktree.path,
                    display_name,
                },
                window,
                focused_dock,
                cx,
            );
        });
    }

    fn render_worktree(
        &self,
        worktree: &GitWorktree,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_current = self.is_current_worktree(worktree);
        let display_name = worktree.directory_name(self.main_worktree_path());
        let path = worktree.path.compact().to_string_lossy().to_string();
        let branch_name = worktree.branch_name().map(str::to_string);
        let sha = worktree.sha.chars().take(7).collect::<String>();

        ListItem::new(SharedString::from(format!("worktree-panel-{index}")))
            .inset(true)
            .spacing(ListItemSpacing::Sparse)
            .toggle_state(is_current)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(
                        Icon::new(if is_current {
                            IconName::Check
                        } else {
                            IconName::GitWorktree
                        })
                        .size(IconSize::Small)
                        .color(if is_current {
                            Color::Accent
                        } else {
                            Color::Muted
                        }),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .child(Label::new(display_name).truncate())
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_1p5()
                                    .when_some(branch_name, |this, branch_name| {
                                        this.child(
                                            Label::new(branch_name)
                                                .size(LabelSize::Small)
                                                .color(Color::Muted),
                                        )
                                        .child(
                                            Label::new("-")
                                                .size(LabelSize::Small)
                                                .color(Color::Muted)
                                                .alpha(0.5),
                                        )
                                    })
                                    .when(!sha.is_empty(), |this| {
                                        this.child(
                                            Label::new(sha)
                                                .size(LabelSize::Small)
                                                .color(Color::Muted),
                                        )
                                        .child(
                                            Label::new("-")
                                                .size(LabelSize::Small)
                                                .color(Color::Muted)
                                                .alpha(0.5),
                                        )
                                    })
                                    .child(
                                        Label::new(path)
                                            .size(LabelSize::Small)
                                            .color(Color::Muted)
                                            .truncate_start()
                                            .flex_1(),
                                    ),
                            ),
                    ),
            )
            .when(!is_current, |this| {
                this.end_slot(
                    IconButton::new(
                        ("open-worktree-in-new-window", index),
                        IconName::ArrowUpRight,
                    )
                    .icon_size(IconSize::Small)
                    .tooltip(Tooltip::text("Open in New Window"))
                    .on_click({
                        let path = worktree.path.clone();
                        move |_, window, cx| {
                            window.dispatch_action(
                                Box::new(OpenWorktreeInNewWindow { path: path.clone() }),
                                cx,
                            );
                        }
                    }),
                )
                .show_end_slot_on_hover()
            })
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.switch_to_worktree(index, window, cx);
            }))
    }

    fn render_empty_state(&self, cx: &App) -> impl IntoElement {
        let message = if !self.project.read(cx).is_local() {
            "Worktree switching is unavailable for this remote project."
        } else if self.project.read(cx).is_via_collab() {
            "Worktree switching is unavailable in collaborative projects."
        } else if self.project.read(cx).active_repository(cx).is_none() {
            "No Git repository is active."
        } else {
            "No linked worktrees found."
        };

        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_4()
            .child(Label::new(message).color(Color::Muted))
    }
}

impl Render for WorktreePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_worktrees = !self.worktrees.is_empty();

        v_flex()
            .id("worktree-panel")
            .key_context("WorktreePanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().colors().panel_background)
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().colors().border_variant)
                    .child(Icon::new(IconName::GitWorktree).size(IconSize::Small))
                    .child(Label::new("Worktrees").size(LabelSize::Small)),
            )
            .child(
                div()
                    .size_full()
                    .when(has_worktrees, |this| {
                        this.child(v_flex().size_full().py_1().children(
                            self.worktrees.iter().enumerate().map(|(index, worktree)| {
                                self.render_worktree(worktree, index, cx).into_any_element()
                            }),
                        ))
                    })
                    .when(!has_worktrees && !self.loading, |this| {
                        this.child(self.render_empty_state(cx))
                    })
                    .when(!has_worktrees && self.loading, |this| {
                        this.child(
                            v_flex()
                                .size_full()
                                .items_center()
                                .justify_center()
                                .child(Label::new("Loading worktrees...").color(Color::Muted)),
                        )
                    })
                    .custom_scrollbars(
                        Scrollbars::for_settings::<WorktreePanelScrollbarAccessor>()
                            .tracked_scroll_handle(&self.scroll_handle)
                            .with_track_along(
                                ScrollAxes::Vertical,
                                cx.theme().colors().panel_background,
                            ),
                        window,
                        cx,
                    ),
            )
    }
}

impl Focusable for WorktreePanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for WorktreePanel {}

impl Panel for WorktreePanel {
    fn persistent_name() -> &'static str {
        "WorktreePanel"
    }

    fn panel_key() -> &'static str {
        WORKTREE_PANEL_KEY
    }

    fn position(&self, _: &Window, cx: &App) -> DockPosition {
        WorktreePanelSettings::get_global(cx).dock
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Left | DockPosition::Right)
    }

    fn set_position(&mut self, position: DockPosition, _: &mut Window, cx: &mut Context<Self>) {
        settings::update_settings_file(self.fs.clone(), cx, move |settings, _| {
            settings.worktree_panel.get_or_insert_default().dock = Some(position.into());
        });
    }

    fn default_size(&self, _: &Window, cx: &App) -> gpui::Pixels {
        WorktreePanelSettings::get_global(cx).default_width
    }

    fn icon(&self, _: &Window, cx: &App) -> Option<IconName> {
        WorktreePanelSettings::get_global(cx)
            .button
            .then_some(IconName::GitWorktree)
    }

    fn icon_tooltip(&self, _window: &Window, _cx: &App) -> Option<&'static str> {
        Some("Worktree Panel")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFocus)
    }

    fn starts_open(&self, _: &Window, cx: &App) -> bool {
        WorktreePanelSettings::get_global(cx).starts_open
    }

    fn activation_priority(&self) -> u32 {
        4
    }

    fn hide_button_setting(&self, _: &App) -> Option<workspace::HideStatusItem> {
        Some(workspace::HideStatusItem::new(|settings| {
            settings.worktree_panel.get_or_insert_default().button = Some(false);
        }))
    }
}
