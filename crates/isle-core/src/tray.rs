//! System tray (Phase 8.3): StatusNotifierItem icons shown in the status pill, and their
//! dbusmenu menus, navigated one level at a time inside the pill.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayStatus {
    Passive,
    Active,
    NeedsAttention,
}

impl TrayStatus {
    pub fn from_dbus(s: &str) -> Self {
        match s {
            "Passive" => Self::Passive,
            "NeedsAttention" => Self::NeedsAttention,
            _ => Self::Active,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TrayIcon {
    /// Straight (non-premultiplied) RGBA pixels.
    Pixmap {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    /// Icon theme name (or absolute path), with the app's extra search path.
    Named { name: String, theme_path: String },
    #[default]
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayItem {
    /// `service/path`, unique per item.
    pub key: String,
    pub id: String,
    pub title: String,
    pub status: TrayStatus,
    pub icon: TrayIcon,
    pub attention_icon: TrayIcon,
    pub has_menu: bool,
    /// The item only offers a menu: a left click opens it instead of `Activate`.
    pub item_is_menu: bool,
    /// Plasma's sign that an app is seeing the screen, in its words.
    pub sharing: Option<String>,
}

impl TrayItem {
    /// Icon to draw for the current status.
    pub fn shown_icon(&self) -> &TrayIcon {
        if self.status == TrayStatus::NeedsAttention && self.attention_icon != TrayIcon::None {
            &self.attention_icon
        } else {
            &self.icon
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuToggle {
    None,
    Check(bool),
    Radio(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuNode {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub separator: bool,
    pub toggle: MenuToggle,
    pub children: Vec<MenuNode>,
}

impl MenuNode {
    pub fn is_submenu(&self) -> bool {
        !self.children.is_empty()
    }

    fn find(&self, id: i32) -> Option<&MenuNode> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(id))
    }
}

/// An open tray menu: the whole tree plus the submenu path being shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenu {
    pub key: String,
    pub title: String,
    pub root: MenuNode,
    stack: Vec<i32>,
    /// First visible row when the level has more rows than fit.
    pub scroll: usize,
}

impl TrayMenu {
    pub fn new(key: String, title: String, root: MenuNode) -> Self {
        Self {
            key,
            title,
            root,
            stack: Vec::new(),
            scroll: 0,
        }
    }

    /// Node whose children are listed now (the root or an entered submenu).
    pub fn current(&self) -> &MenuNode {
        self.stack
            .last()
            .and_then(|id| self.root.find(*id))
            .unwrap_or(&self.root)
    }

    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// Visible rows of the current level.
    pub fn rows(&self) -> impl Iterator<Item = &MenuNode> {
        self.current().children.iter().filter(|c| c.visible)
    }

    pub fn enter(&mut self, id: i32) -> bool {
        match self.current().children.iter().find(|c| c.id == id) {
            Some(node) if node.is_submenu() && node.enabled => {
                self.stack.push(id);
                self.scroll = 0;
                true
            }
            _ => false,
        }
    }

    pub fn back(&mut self) -> bool {
        self.scroll = 0;
        self.stack.pop().is_some()
    }

    /// Scrolls by `step` rows, keeping `visible` rows on screen.
    pub fn scroll_by(&mut self, step: i32, visible: usize) -> bool {
        let max = self.rows().count().saturating_sub(visible);
        let next = (self.scroll as i32 + step).clamp(0, max as i32) as usize;
        let changed = next != self.scroll;
        self.scroll = next;
        changed
    }

    /// Swaps in an updated tree (the app changed its menu), keeping the submenu path
    /// while it still exists.
    pub fn replace_root(&mut self, root: MenuNode) {
        self.root = root;
        while let Some(id) = self.stack.last() {
            if self.root.find(*id).is_some_and(MenuNode::is_submenu) {
                break;
            }
            self.stack.pop();
        }
    }
}

/// A user action on a tray item, carried out on the D-Bus thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    /// Press the only entry of its menu ("End" of a shared screen); with more, open it.
    Stop {
        key: String,
    },
    Activate {
        key: String,
        x: i32,
        y: i32,
    },
    SecondaryActivate {
        key: String,
        x: i32,
        y: i32,
    },
    Scroll {
        key: String,
        delta: i32,
    },
    /// Fetch the dbusmenu (or ask the app to show its own menu if it has none).
    OpenMenu {
        key: String,
        x: i32,
        y: i32,
    },
    MenuClicked {
        key: String,
        id: i32,
    },
    MenuAboutToShow {
        key: String,
        id: i32,
    },
    MenuClosed,
}

/// `_File` → `File`, `__` → `_` (dbusmenu mnemonics).
pub fn strip_mnemonic(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '_' {
            if chars.peek() == Some(&'_') {
                out.push('_');
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: i32, label: &str, children: Vec<MenuNode>) -> MenuNode {
        MenuNode {
            id,
            label: label.into(),
            enabled: true,
            visible: true,
            separator: false,
            toggle: MenuToggle::None,
            children,
        }
    }

    #[test]
    fn menu_navigates_submenus_and_survives_updates() {
        let tree = node(
            0,
            "",
            vec![
                node(1, "Abrir", vec![]),
                node(2, "Más", vec![node(3, "Hola", vec![])]),
            ],
        );
        let mut menu = TrayMenu::new("k".into(), "App".into(), tree.clone());
        assert_eq!(menu.rows().count(), 2);
        assert!(!menu.enter(1), "a plain item is not a submenu");
        assert!(menu.enter(2));
        assert_eq!(menu.rows().next().unwrap().label, "Hola");

        // The app drops the submenu: the menu falls back to the root.
        menu.replace_root(node(0, "", vec![node(1, "Abrir", vec![])]));
        assert_eq!(menu.depth(), 0);
        assert!(!menu.back());
    }

    #[test]
    fn mnemonics_are_stripped() {
        assert_eq!(strip_mnemonic("_Salir"), "Salir");
        assert_eq!(strip_mnemonic("a__b"), "a_b");
    }
}
