//! Spanish date labels, reset countdowns and calendar arithmetic.

use super::*;

pub(in crate::renderer) fn spanish_weekday_short(wd: chrono::Weekday) -> &'static str {
    match wd {
        chrono::Weekday::Mon => "Lun",
        chrono::Weekday::Tue => "Mar",
        chrono::Weekday::Wed => "Mié",
        chrono::Weekday::Thu => "Jue",
        chrono::Weekday::Fri => "Vie",
        chrono::Weekday::Sat => "Sáb",
        chrono::Weekday::Sun => "Dom",
    }
}

pub(in crate::renderer) fn spanish_month_short(m: u32) -> &'static str {
    match m {
        1 => "ene",
        2 => "feb",
        3 => "mar",
        4 => "abr",
        5 => "may",
        6 => "jun",
        7 => "jul",
        8 => "ago",
        9 => "sep",
        10 => "oct",
        11 => "nov",
        _ => "dic",
    }
}

pub(in crate::renderer) fn spanish_month_full(m: u32) -> &'static str {
    match m {
        1 => "Enero",
        2 => "Febrero",
        3 => "Marzo",
        4 => "Abril",
        5 => "Mayo",
        6 => "Junio",
        7 => "Julio",
        8 => "Agosto",
        9 => "Septiembre",
        10 => "Octubre",
        11 => "Noviembre",
        _ => "Diciembre",
    }
}

pub(in crate::renderer) fn format_reset_countdown(rfc3339: Option<&str>) -> String {
    let Some(raw) = rfc3339 else {
        return "disponible".to_string();
    };
    let Ok(target) = chrono::DateTime::parse_from_rfc3339(raw) else {
        return String::new();
    };
    let secs = target.timestamp() - clock::now_utc().timestamp();
    if secs <= 60 {
        return "reinicia pronto".to_string();
    }
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("reinicia en {days}d {hours}h")
    } else if hours > 0 {
        format!("reinicia en {hours}h {mins}m")
    } else {
        format!("reinicia en {mins}m")
    }
}

pub(in crate::renderer) fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let next = NaiveDate::from_ymd_opt(ny, nm, 1).unwrap();
    let curr = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    (next - curr).num_days() as u32
}

/// "45 min", "2 h", "2 h 15 min".
pub(in crate::renderer) fn duration_label(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Time in a call.
pub(in crate::renderer) fn elapsed_label(minutes: u32) -> String {
    match minutes {
        0 => "ahora".into(),
        m => duration_label(m),
    }
}
