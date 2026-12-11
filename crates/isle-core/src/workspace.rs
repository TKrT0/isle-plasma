//! Workspace pill (Phase 8.4): virtual desktops and KDE activities at the top-left
//! corner. It only appears when there is something to switch between.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desktop {
    pub id: String,
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KdeActivity {
    pub id: String,
    pub name: String,
}

/// What the workspace pill shows; it redraws only when this changes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkspaceView {
    /// In KWin's order.
    pub desktops: Vec<Desktop>,
    pub activities: Vec<KdeActivity>,
    pub current_activity: String,
    pub hidden: bool,
    /// Window dodging, as in `StatusView`.
    pub tuck: i32,
    pub lift: i32,
    pub flush: bool,
    pub merge: i32,
    /// Pointer over the surface, for hover feedback.
    pub pointer: Option<(i32, i32)>,
}

impl WorkspaceView {
    /// More than one desktop or activity: worth showing.
    pub fn worth_showing(&self) -> bool {
        self.desktops.len() > 1 || self.activities.len() > 1
    }

    pub fn active_desktop(&self) -> Option<usize> {
        self.desktops.iter().position(|d| d.active)
    }

    /// Desktop `step` places away from the active one, wrapping around.
    pub fn desktop_after(&self, step: i32) -> Option<&Desktop> {
        let n = self.desktops.len() as i32;
        if n < 2 {
            return None;
        }
        let cur = self.active_desktop().unwrap_or(0) as i32;
        self.desktops.get((cur + step).rem_euclid(n) as usize)
    }

    pub fn current_activity_name(&self) -> Option<&str> {
        self.activities
            .iter()
            .find(|a| a.id == self.current_activity)
            .map(|a| a.name.as_str())
    }

    /// KdeActivity after the current one, wrapping around.
    pub fn next_activity(&self) -> Option<&KdeActivity> {
        if self.activities.len() < 2 {
            return None;
        }
        let i = self
            .activities
            .iter()
            .position(|a| a.id == self.current_activity)
            .map_or(0, |i| i + 1);
        self.activities.get(i % self.activities.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk(id: &str, active: bool) -> Desktop {
        Desktop {
            id: id.into(),
            name: id.into(),
            active,
        }
    }

    #[test]
    fn switches_desktops_and_activities_with_wraparound() {
        let mut view = WorkspaceView {
            desktops: vec![desk("a", false), desk("b", false), desk("c", true)],
            ..Default::default()
        };
        assert!(view.worth_showing());
        assert_eq!(view.desktop_after(1).unwrap().id, "a");
        assert_eq!(view.desktop_after(-1).unwrap().id, "b");

        view.desktops.truncate(1);
        assert!(!view.worth_showing());
        assert!(view.desktop_after(1).is_none());

        view.activities = vec![
            KdeActivity {
                id: "x".into(),
                name: "Trabajo".into(),
            },
            KdeActivity {
                id: "y".into(),
                name: "Casa".into(),
            },
        ];
        view.current_activity = "y".into();
        assert_eq!(view.next_activity().unwrap().id, "x");
        assert_eq!(view.current_activity_name(), Some("Casa"));
    }
}
