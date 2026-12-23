use nova_desktop_info::{Desktop, FocusedWindow, Output, WorkspaceId};
use std::collections::HashMap;

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Scene {
    shown: Vec<WorkspaceId>,
    layout: u64,
    window: String,
    title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Title,
    Windows,
}

impl Scene {
    fn next(&self, output: &Output, focused: Option<&FocusedWindow>) -> Self {
        let shown = output.workspaces.iter().filter(|workspace| workspace.active).map(|workspace| workspace.id);
        let (window, title) = match focused.filter(|_| output.focused) {
            Some(focused) => (focused.id.clone(), focused.title.clone()),
            None => (self.window.clone(), self.title.clone()),
        };
        Self { shown: shown.collect(), layout: output.layout, window, title }
    }

    pub fn change_from(&self, before: &Self) -> Option<Change> {
        if self == before {
            None
        } else if (&self.shown, self.layout, &self.window) == (&before.shown, before.layout, &before.window) {
            Some(Change::Title)
        } else {
            Some(Change::Windows)
        }
    }
}

#[derive(Default)]
pub(crate) struct Scenes {
    of: HashMap<String, Scene>,
}

impl Scenes {
    pub fn follow(&mut self, desktop: &Desktop) -> bool {
        let next = desktop.outputs.iter().map(|output| {
            let before = self.of.get(&output.name).cloned().unwrap_or_default();
            (output.name.clone(), before.next(output, desktop.focused_window.as_ref()))
        });
        let next: HashMap<String, Scene> = next.collect();
        let changed = next != self.of;
        self.of = next;
        changed
    }

    pub fn of(&self, output: &str) -> Option<&Scene> {
        self.of.get(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_desktop_info::Workspace;

    fn output(name: &str, workspace: WorkspaceId, focused: bool) -> Output {
        let workspace = Workspace {
            id: workspace,
            name: workspace.to_string(),
            active: true,
            focused,
            urgent: false,
            empty: false,
            fullscreen: false,
            special: false,
            shown_elsewhere: false,
        };
        Output { name: name.into(), focused, workspaces: vec![workspace], layout: 0 }
    }

    fn desktop(focused: Option<(&str, &str)>) -> Desktop {
        let window =
            |(id, title): (&str, &str)| FocusedWindow { id: id.into(), app_id: "app".into(), title: title.into() };
        Desktop {
            compositor: "test".into(),
            capabilities: Vec::new(),
            outputs: vec![output("DP-1", 1, true), output("DP-2", 2, false)],
            focused_window: focused.map(window),
            keyboard_layout: None,
        }
    }

    fn change(scenes: &mut Scenes, output: &str, desktop: &Desktop) -> Option<Change> {
        let before = scenes.of(output).cloned().unwrap_or_default();
        scenes.follow(desktop);
        scenes.of(output).and_then(|scene| scene.change_from(&before))
    }

    #[test]
    fn a_new_title_is_told_from_a_new_window_even_with_the_same_title() {
        let mut scenes = Scenes::default();
        assert!(scenes.follow(&desktop(Some(("a", "Mail")))));
        assert!(!scenes.follow(&desktop(Some(("a", "Mail")))));
        assert_eq!(change(&mut scenes, "DP-1", &desktop(Some(("a", "Mail (1)")))), Some(Change::Title));
        assert_eq!(change(&mut scenes, "DP-1", &desktop(Some(("b", "Mail (1)")))), Some(Change::Windows));
    }

    #[test]
    fn a_window_that_moved_or_another_workspace_is_a_change_of_windows() {
        let mut scenes = Scenes::default();
        scenes.follow(&desktop(None));
        let mut moved = desktop(None);
        moved.outputs[0].layout = 1;
        assert_eq!(change(&mut scenes, "DP-1", &moved), Some(Change::Windows));
        moved.outputs[0].workspaces[0].id = 5;
        assert_eq!(change(&mut scenes, "DP-1", &moved), Some(Change::Windows));
        assert_eq!(change(&mut scenes, "DP-2", &moved), None);
    }

    #[test]
    fn losing_the_focus_to_a_panel_or_another_screen_changes_nothing_on_this_one() {
        let mut scenes = Scenes::default();
        scenes.follow(&desktop(Some(("a", "Mail"))));
        assert_eq!(change(&mut scenes, "DP-1", &desktop(None)), None);
        let mut away = desktop(Some(("c", "Editor")));
        away.outputs[0].focused = false;
        away.outputs[1].focused = true;
        assert_eq!(change(&mut scenes, "DP-1", &away), None);
        assert_eq!(scenes.of("DP-2").map(|scene| scene.window.as_str()), Some("c"));
    }
}
