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

/// Order between windows for a notification: the sender's own process beats any name match
/// (several windows of one app: the one that sent it). 0 = not a candidate.
pub fn window_rank(window_pid: Option<u32>, sender_pid: Option<u32>, score: u8) -> u8 {
    if window_pid.is_some() && window_pid == sender_pid {
        4
    } else {
        score
    }
}

/// Desktop entry name safe to hand to `gtk-launch`; the value comes from the app.
pub fn valid_desktop_entry(entry: &str) -> Option<&str> {
    let entry = entry.trim().trim_end_matches(".desktop");
    (!entry.is_empty()
        && !entry.starts_with(['-', '.'])
        && entry
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
    .then_some(entry)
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

/// Whether the app that PulseAudio or the kernel calls `app` owns a window with `app_id`.
pub fn same_app(app_id: &str, app: &str) -> bool {
    let plain = |s: &str| -> String {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    let (id, tail, app) = (plain(app_id), plain(last_segment(app_id)), plain(app));
    // Browsers built on Chromium, and the web apps they install.
    let chromium = ["chrom", "brave", "vivaldi", "edge"];
    (app.len() >= 3 && id.contains(&app))
        || (tail.len() >= 3 && app.contains(&tail))
        || (app.contains("chrom") && chromium.iter().any(|b| id.contains(b)))
}

/// The call service named in a window title, and the meeting if the title has it.
pub fn call_service(title: &str) -> Option<(&'static str, Option<String>)> {
    // "Meet: abc" and "(2) Discord" read as "Meet - abc" and "Discord".
    let title = title.replacen("Meet: ", "Meet - ", 1).replace(" — ", " - ");
    let title = title.replace(" – ", " - ").replace(" | ", " - ");
    let parts: Vec<&str> = title
        .split(" - ")
        .map(|p| match p.trim().split_once(") ") {
            Some((n, rest)) if n.starts_with('(') => rest,
            _ => p.trim(),
        })
        .collect();
    let (at, service) = parts.iter().enumerate().find_map(|(i, part)| {
        Some((
            i,
            match part.to_lowercase().as_str() {
                "meet" | "google meet" => "Meet",
                "microsoft teams" => "Teams",
                "zoom" | "zoom meeting" | "reunión de zoom" | "zoom workplace" => "Zoom",
                "jitsi meet" => "Jitsi",
                "whatsapp" | "whatsapp web" => "WhatsApp",
                "discord" => "Discord",
                "slack" => "Slack",
                "webex" | "cisco webex" => "Webex",
                _ => return None,
            },
        ))
    })?;
    // Elsewhere the title is the open chat, not the call.
    let meeting = match service {
        "Meet" => parts[at + 1..]
            .iter()
            .find(|p| !p.eq_ignore_ascii_case("meet")),
        "Jitsi" => parts[..at].first(),
        _ => None,
    };
    const BROWSERS: [&str; 6] = [
        "chrom",
        "firefox",
        "brave",
        "vivaldi",
        "edge",
        "zen browser",
    ];
    let meeting = meeting
        .filter(|p| !p.is_empty() && !BROWSERS.iter().any(|b| p.to_lowercase().contains(b)))
        .map(|p| p.to_string());
    Some((service, meeting))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_call_from_the_title() {
        let meet = |m: &str| Some(("Meet", Some(m.to_string())));
        for title in [
            "Meet: abc-defg-hij - Google Chrome",
            "Meet – abc-defg-hij — Mozilla Firefox",
            "Google Meet - Meet: abc-defg-hij",
        ] {
            assert_eq!(call_service(title), meet("abc-defg-hij"), "{title}");
        }
        assert_eq!(call_service("Google Meet - Brave"), Some(("Meet", None)));
        assert_eq!(call_service("Zoom Meeting"), Some(("Zoom", None)));
        assert_eq!(
            call_service("(2) Discord | #general | Casa"),
            Some(("Discord", None))
        );
        assert_eq!(
            call_service("Chat | Juan | Microsoft Teams - Google Chrome"),
            Some(("Teams", None))
        );
        assert_eq!(call_service("Cómo usar Zoom - YouTube"), None);
    }

    #[test]
    fn tells_which_windows_an_app_owns() {
        assert!(same_app("google-chrome", "Google Chrome"));
        assert!(same_app("org.mozilla.firefox", "Firefox"));
        assert!(same_app("brave-browser", "Chromium"));
        assert!(same_app("chrome-kjgfgldnnf-Default", "Google Chrome"));
        assert!(!same_app("org.kde.konsole", "Firefox"));
        assert!(!same_app("", "Firefox"));
    }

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
    fn the_sender_process_beats_the_name() {
        assert_eq!(window_rank(Some(7), Some(7), 0), 4);
        assert_eq!(window_rank(Some(8), Some(7), 3), 3);
        assert_eq!(window_rank(None, None, 2), 2);
    }

    #[test]
    fn only_plain_names_are_launched() {
        assert_eq!(
            valid_desktop_entry("org.kde.dolphin.desktop"),
            Some("org.kde.dolphin")
        );
        for bad in ["", "-x", "../x", "/usr/x", "a b", "x;y", ".desktop"] {
            assert_eq!(valid_desktop_entry(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn names_windows_from_app_id() {
        assert_eq!(pretty_app_name("org.kde.dolphin", "x"), "Dolphin");
        assert_eq!(pretty_app_name("", "Mi ventana"), "Mi ventana");
    }
}
