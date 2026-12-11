//! Matching notifications to KWin windows (click-to-focus) and naming windows that
//! demand attention.

/// How well a window (`app_id`, `title`) matches a notification sender. 0 = no match,
/// 3 = exact desktop entry. Callers focus the best-scoring window.
pub fn match_score(app_id: &str, title: &str, desktop_entry: Option<&str>, app_name: &str) -> u8 {
    let app_id = app_id.trim().to_ascii_lowercase();
    let entry = desktop_entry
        .map(|e| e.trim().trim_end_matches(".desktop").to_ascii_lowercase())
        .filter(|e| !e.is_empty());
    let name = app_name.trim().to_ascii_lowercase().replace(' ', "");

    if !app_id.is_empty() {
        if entry.as_deref() == Some(app_id.as_str()) {
            return 3;
        }
        let id_tail = last_segment(&app_id);
        if let Some(entry) = &entry
            && last_segment(entry) == id_tail
        {
            return 2;
        }
        if !name.is_empty() && (name == app_id || name == id_tail) {
            return 2;
        }
    }
    if name.chars().count() >= 3 && title.to_ascii_lowercase().replace(' ', "").contains(&name) {
        return 1;
    }
    0
}

/// Human name for a window from its app id: `org.kde.dolphin` → `Dolphin`.
pub fn pretty_app_name(app_id: &str, title: &str) -> String {
    let tail = last_segment(app_id.trim());
    if tail.is_empty() {
        return title.trim().to_string();
    }
    let mut chars = tail.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => title.trim().to_string(),
    }
}

fn last_segment(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_exact_entry_then_tail_then_title() {
        assert_eq!(
            match_score("org.kde.dolphin", "", Some("org.kde.dolphin"), ""),
            3
        );
        assert_eq!(
            match_score("dolphin", "", Some("org.kde.dolphin.desktop"), ""),
            2
        );
        assert_eq!(match_score("discord", "", None, "Discord"), 2);
        assert_eq!(match_score("", "Firefox — Descargas", None, "Firefox"), 1);
        assert_eq!(
            match_score("org.kde.konsole", "~", Some("firefox"), "Firefox"),
            0
        );
    }

    #[test]
    fn names_windows_from_app_id() {
        assert_eq!(pretty_app_name("org.kde.dolphin", "x"), "Dolphin");
        assert_eq!(pretty_app_name("", "Mi ventana"), "Mi ventana");
    }
}
