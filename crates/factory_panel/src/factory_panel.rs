use anyhow::Result;
use gpui::{
    Action, App, AsyncWindowContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, ParentElement, Render, SharedString, Styled, Subscription, WeakEntity, Window,
    actions, div, px,
};
use project::Project;
use ui::{Color, Icon, IconName, IconSize, Label, LabelCommon as _, LabelSize, prelude::*};
use util::rel_path::RelPath;
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
};

actions!(
    factory_panel,
    [
        /// Toggles focus on the factory panel.
        ToggleFocus
    ]
);

const FACTORY_PANEL_KEY: &str = "FactoryPanel";
const BACKLOG_PATH: &str = "stories/backlog";
const FINISHED_PATH: &str = "stories/finished";
const REJECTED_PATH: &str = "stories/rejected";
const ICEBOX_PATH: &str = "stories/icebox";
const ACCEPTED_PATH: &str = "stories/accepted";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct StoryCounts {
    backlog: usize,
    finished: usize,
    rejected: usize,
    icebox: usize,
    accepted: usize,
}

impl StoryCounts {
    fn add(&mut self, other: StoryCounts) {
        self.backlog += other.backlog;
        self.finished += other.finished;
        self.rejected += other.rejected;
        self.icebox += other.icebox;
        self.accepted += other.accepted;
    }
}

struct WorktreeStoryCounts {
    name: SharedString,
    counts: StoryCounts,
}

pub struct FactoryPanel {
    project: Entity<Project>,
    focus_handle: FocusHandle,
    counts: StoryCounts,
    worktree_counts: Vec<WorktreeStoryCounts>,
    _subscriptions: Vec<Subscription>,
}

impl FactoryPanel {
    pub async fn load(
        workspace: WeakEntity<Workspace>,
        mut cx: AsyncWindowContext,
    ) -> Result<Entity<Self>> {
        workspace.update_in(&mut cx, |workspace, window, cx| {
            FactoryPanel::new(workspace, window, cx)
        })
    }

    fn new(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let project = workspace.project().clone();

        cx.new(|cx| {
            let focus_handle = cx.focus_handle();
            let mut panel = Self {
                project: project.clone(),
                focus_handle,
                counts: StoryCounts::default(),
                worktree_counts: Vec::new(),
                _subscriptions: Vec::new(),
            };

            panel._subscriptions.push(cx.subscribe_in(
                &project,
                window,
                |panel: &mut Self, _, event: &project::Event, _, cx| match event {
                    project::Event::WorktreeUpdatedEntries(_, _)
                    | project::Event::WorktreeAdded(_)
                    | project::Event::WorktreeRemoved(_)
                    | project::Event::WorktreeOrderChanged => {
                        panel.refresh_counts(cx);
                    }
                    _ => {}
                },
            ));

            panel.refresh_counts(cx);
            panel
        })
    }

    fn refresh_counts(&mut self, cx: &mut Context<Self>) {
        let project = self.project.read(cx);
        let mut counts = StoryCounts::default();
        let mut worktree_counts = Vec::new();

        for worktree in project.visible_worktrees(cx) {
            let worktree = worktree.read(cx);
            let snapshot = worktree.snapshot();
            let current_counts = count_story_paths(
                snapshot
                    .entries(true, 0)
                    .map(|entry| (entry.path.as_ref(), entry.is_file(), entry.is_hidden)),
            );
            counts.add(current_counts);
            worktree_counts.push(WorktreeStoryCounts {
                name: worktree.root_name_str().to_string().into(),
                counts: current_counts,
            });
        }

        self.counts = counts;
        self.worktree_counts = worktree_counts;
        cx.notify();
    }

    fn render_count_row(&self, label: &'static str, count: usize) -> impl IntoElement {
        h_flex()
            .w_full()
            .justify_between()
            .gap_2()
            .px_3()
            .py_2()
            .child(Label::new(label).size(LabelSize::Small))
            .child(
                Label::new(count.to_string())
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
    }

    fn render_worktree_count_row(&self, worktree: &WorktreeStoryCounts) -> impl IntoElement {
        h_flex()
            .w_full()
            .justify_between()
            .gap_2()
            .px_3()
            .py_1()
            .child(
                Label::new(worktree.name.clone())
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .child(
                Label::new(format!(
                    "{} / {} / {} / {} / {}",
                    worktree.counts.backlog,
                    worktree.counts.finished,
                    worktree.counts.rejected,
                    worktree.counts.icebox,
                    worktree.counts.accepted
                ))
                .size(LabelSize::XSmall)
                .color(Color::Muted),
            )
    }
}

impl Render for FactoryPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("factory-panel")
            .key_context("FactoryPanel")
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
                    .child(Icon::new(IconName::ListTodo).size(IconSize::Small))
                    .child(Label::new("Factory").size(LabelSize::Small)),
            )
            .child(
                v_flex()
                    .w_full()
                    .py_1()
                    .child(self.render_count_row("Backlog", self.counts.backlog))
                    .child(self.render_count_row("Finished", self.counts.finished))
                    .child(self.render_count_row("Rejected", self.counts.rejected))
                    .child(self.render_count_row("Icebox", self.counts.icebox))
                    .child(self.render_count_row("Accepted", self.counts.accepted))
                    .when(self.worktree_counts.len() > 1, |this| {
                        this.child(
                            div()
                                .mt_2()
                                .pt_2()
                                .border_t_1()
                                .border_color(cx.theme().colors().border_variant)
                                .children(
                                    self.worktree_counts
                                        .iter()
                                        .map(|worktree| self.render_worktree_count_row(worktree)),
                                ),
                        )
                    }),
            )
    }
}

impl Focusable for FactoryPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EventEmitter<PanelEvent> for FactoryPanel {}

impl Panel for FactoryPanel {
    fn persistent_name() -> &'static str {
        "FactoryPanel"
    }

    fn panel_key() -> &'static str {
        FACTORY_PANEL_KEY
    }

    fn position(&self, _: &Window, _: &App) -> DockPosition {
        DockPosition::Right
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        matches!(position, DockPosition::Right)
    }

    fn set_position(&mut self, _: DockPosition, _: &mut Window, _: &mut Context<Self>) {}

    fn default_size(&self, _: &Window, _: &App) -> gpui::Pixels {
        px(260.)
    }

    fn icon(&self, _: &Window, _: &App) -> Option<IconName> {
        Some(IconName::ListTodo)
    }

    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        Some("Factory Panel")
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(ToggleFocus)
    }

    fn activation_priority(&self) -> u32 {
        5
    }
}

fn count_story_paths<'a>(paths: impl Iterator<Item = (&'a RelPath, bool, bool)>) -> StoryCounts {
    let backlog_path = RelPath::unix(BACKLOG_PATH).expect("valid backlog path");
    let finished_path = RelPath::unix(FINISHED_PATH).expect("valid finished path");
    let rejected_path = RelPath::unix(REJECTED_PATH).expect("valid rejected path");
    let icebox_path = RelPath::unix(ICEBOX_PATH).expect("valid icebox path");
    let accepted_path = RelPath::unix(ACCEPTED_PATH).expect("valid accepted path");
    let mut counts = StoryCounts::default();

    for (path, is_file, is_hidden) in paths {
        if !is_file || is_hidden {
            continue;
        }

        if path.starts_with(backlog_path) {
            counts.backlog += 1;
        } else if path.starts_with(finished_path) {
            counts.finished += 1;
        } else if path.starts_with(rejected_path) {
            counts.rejected += 1;
        } else if path.starts_with(icebox_path) {
            counts.icebox += 1;
        } else if path.starts_with(accepted_path) {
            counts.accepted += 1;
        }
    }

    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_story_files_by_folder() {
        let paths = [
            ("stories/backlog/one.md", true, false),
            ("stories/backlog/nested/two.md", true, false),
            ("stories/backlog/.hidden.md", true, true),
            ("stories/backlog", false, false),
            ("stories/finished/done.md", true, false),
            ("stories/finished/.hidden-done.md", true, true),
            ("stories/finished", false, false),
            ("stories/rejected/nope.md", true, false),
            ("stories/rejected/nested/also-nope.md", true, false),
            ("stories/rejected/.hidden-nope.md", true, true),
            ("stories/rejected", false, false),
            ("stories/icebox/later.md", true, false),
            ("stories/icebox/nested/maybe.md", true, false),
            ("stories/icebox/.hidden-later.md", true, true),
            ("stories/icebox", false, false),
            ("stories/accepted/ship-it.md", true, false),
            ("stories/accepted/nested/approved.md", true, false),
            ("stories/accepted/.hidden-approved.md", true, true),
            ("stories/accepted", false, false),
            ("stories/other/ignored.md", true, false),
        ];

        let counts = count_story_paths(paths.into_iter().map(|(path, is_file, is_hidden)| {
            (
                RelPath::unix(path).expect("valid test relative path"),
                is_file,
                is_hidden,
            )
        }));

        assert_eq!(
            counts,
            StoryCounts {
                backlog: 2,
                finished: 1,
                rejected: 2,
                icebox: 2,
                accepted: 2
            }
        );
    }
}
