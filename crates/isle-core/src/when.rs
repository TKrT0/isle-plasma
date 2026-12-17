//! Reads when a reminder is for from how people write it in Spanish: `llamar al banco
//! 17:30`, `renta cada mes el 1`, `en 20 min sacar la pasta`.

use chrono::{DateTime, Datelike, Days, Duration, Local, Months, NaiveDate, NaiveDateTime};
use chrono::{NaiveTime, TimeZone, Timelike};

/// When a reminder comes back after it rings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Minutes(u32),
    Days(u32),
    /// Bit 0 is Monday.
    Weekdays(u8),
    /// On this day, or on the last one of shorter months.
    Month(u32),
}

const WORKWEEK: u8 = 0b1_1111;
const WEEKDAYS: [(&str, &str); 7] = [
    ("lunes", "lun"),
    ("martes", "mar"),
    ("miercoles", "mié"),
    ("jueves", "jue"),
    ("viernes", "vie"),
    ("sabado", "sáb"),
    ("domingo", "dom"),
];
const MONTHS: [&str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
];
const MONTH_NAMES: [&str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];

impl Repeat {
    /// How it is stored: `m120`, `d1`, `w5`, `M31`.
    pub fn encode(self) -> String {
        match self {
            Self::Minutes(n) => format!("m{n}"),
            Self::Days(n) => format!("d{n}"),
            Self::Weekdays(mask) => format!("w{mask}"),
            Self::Month(day) => format!("M{day}"),
        }
    }

    pub fn decode(text: &str) -> Option<Self> {
        let n: u32 = text.get(1..)?.parse().ok().filter(|n| *n > 0)?;
        match text.get(..1)? {
            "m" => Some(Self::Minutes(n)),
            "d" => Some(Self::Days(n)),
            "w" => Some(Self::Weekdays(u8::try_from(n).ok()? & 0x7f))
                .filter(|r| *r != Self::Weekdays(0)),
            "M" if n <= 31 => Some(Self::Month(n)),
            _ => None,
        }
    }

    /// First time after `now` in the series that `due` belongs to.
    pub fn next(self, due: NaiveDateTime, now: NaiveDateTime) -> NaiveDateTime {
        if due > now {
            return due;
        }
        let late = now - due;
        match self {
            Self::Minutes(n) => {
                let n = i64::from(n);
                due + Duration::minutes((late.num_minutes() / n + 1) * n)
            }
            Self::Days(n) => {
                let n = i64::from(n);
                due + Duration::days((late.num_days() / n + 1) * n)
            }
            Self::Weekdays(mask) => first_weekday(mask, due.time(), now),
            Self::Month(day) => first_month_day(day, due.time(), now),
        }
    }
}

fn first_weekday(mask: u8, time: NaiveTime, now: NaiveDateTime) -> NaiveDateTime {
    (0..=7)
        .map(|n| (now.date() + Days::new(n)).and_time(time))
        .find(|at| mask >> at.weekday().num_days_from_monday() & 1 == 1 && *at > now)
        .unwrap_or(now + Duration::days(7))
}

fn first_month_day(day: u32, time: NaiveTime, now: NaiveDateTime) -> NaiveDateTime {
    let first = now.date().with_day(1).unwrap_or(now.date());
    (0..=1)
        .map(|n| {
            let month = first + Months::new(n);
            let last = month + Months::new(1) - Days::new(1);
            month
                .with_day(day.min(last.day()))
                .unwrap_or(last)
                .and_time(time)
        })
        .find(|at| *at > now)
        .unwrap_or(now + Duration::days(30))
}

/// What was understood of a reminder's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    pub title: String,
    pub due: Option<NaiveDateTime>,
    pub repeat: Option<Repeat>,
}

/// An hour as written: `ambiguous` when it may be in the morning or the afternoon.
#[derive(Clone, Copy)]
struct Hour {
    time: NaiveTime,
    ambiguous: bool,
}

impl Hour {
    /// The usual reading when nothing else tells: 7 to 11 in the morning, 1 to 6 in the
    /// afternoon.
    fn usual(self) -> NaiveTime {
        if self.ambiguous && self.time.hour() < 7 {
            self.later()
        } else {
            self.time
        }
    }

    fn later(self) -> NaiveTime {
        self.time + Duration::hours(12)
    }
}

fn hm(hour: u32, minute: u32) -> Option<NaiveTime> {
    NaiveTime::from_hms_opt(hour, minute, 0)
}

struct Words<'a> {
    raw: Vec<&'a str>,
    /// Lower case, without accents or punctuation at the ends.
    norm: Vec<String>,
    used: Vec<bool>,
}

impl<'a> Words<'a> {
    fn new(text: &'a str) -> Self {
        let raw: Vec<&str> = text.split_whitespace().collect();
        let norm: Vec<String> = raw.iter().map(|w| normalize(w)).collect();
        let used = vec![false; raw.len()];
        Self { raw, norm, used }
    }

    /// The word at `i`, unless something else already took it.
    fn at(&self, i: usize) -> &str {
        match self.used.get(i) {
            Some(false) => &self.norm[i],
            _ => "",
        }
    }

    fn before(&self, i: usize) -> &str {
        i.checked_sub(1).map_or("", |i| self.at(i))
    }

    fn take(&mut self, from: usize, len: usize) {
        self.used[from..from + len].fill(true);
    }

    fn matches(&self, i: usize, words: &[&str]) -> bool {
        words.iter().enumerate().all(|(n, w)| self.at(i + n) == *w)
    }
}

fn normalize(word: &str) -> String {
    word.trim_matches(|c: char| ",.;:!?¡¿".contains(c))
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' => 'u',
            c => c,
        })
        .collect()
}

fn weekday(word: &str) -> Option<u32> {
    let at = |(full, _): &(&str, &str)| *full == word || (word == "sabados" && *full == "sabado");
    if word == "domingos" {
        return Some(6);
    }
    WEEKDAYS.iter().position(at).map(|i| i as u32)
}

fn amount(word: &str) -> Option<u32> {
    match word {
        "un" | "una" => Some(1),
        "dos" => Some(2),
        "tres" => Some(3),
        "cinco" => Some(5),
        "diez" => Some(10),
        _ => word.parse().ok().filter(|n| (1..=999).contains(n)),
    }
}

enum Unit {
    Minutes(u32),
    Days(u32),
    Months,
}

fn unit(word: &str) -> Option<Unit> {
    match word {
        "m" | "min" | "mins" | "minuto" | "minutos" => Some(Unit::Minutes(1)),
        "h" | "hr" | "hrs" | "hora" | "horas" => Some(Unit::Minutes(60)),
        "dia" | "dias" => Some(Unit::Days(1)),
        "semana" | "semanas" => Some(Unit::Days(7)),
        "mes" => Some(Unit::Months),
        _ => None,
    }
}

/// `20min`, `2h`: the number and its unit in one word.
fn glued(word: &str) -> Option<(u32, Unit)> {
    let split = word.find(|c: char| !c.is_ascii_digit())?;
    Some((amount(&word[..split])?, unit(&word[split..])?))
}

/// `17:30`, `5:30`, `5:30pm`, `5pm`; a bare `5` only with `bare`.
fn clock(word: &str, bare: bool) -> Option<Hour> {
    let (digits, half) = match word {
        w if w.ends_with("am") => (&w[..w.len() - 2], Some(false)),
        w if w.ends_with("pm") => (&w[..w.len() - 2], Some(true)),
        w => (w, None),
    };
    let (h, m) = match digits.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h, m.parse().ok()?),
        Some(_) => return None,
        None if bare || half.is_some() => (digits, 0),
        None => return None,
    };
    if h.is_empty() || h.len() > 2 {
        return None;
    }
    let hour: u32 = h.parse().ok()?;
    let time = match half {
        Some(pm) if (1..=12).contains(&hour) => hm(hour % 12 + if pm { 12 } else { 0 }, m)?,
        Some(_) => return None,
        None => hm(hour, m)?,
    };
    let ambiguous = half.is_none() && (1..=11).contains(&hour) && !h.starts_with('0');
    Some(Hour { time, ambiguous })
}

fn take_time(w: &mut Words) -> Option<Hour> {
    for i in 0..w.raw.len() {
        let said = w.matches(i, &["a", "las"]) || w.matches(i, &["a", "la"]);
        let (at, len) = if said { (i + 2, 3) } else { (i, 1) };
        if let Some(mut hour) = clock(w.at(at), said) {
            let next = at + 1;
            let half = match w.at(next) {
                "am" | "a.m" => Some((false, 1)),
                "pm" | "p.m" => Some((true, 1)),
                "de" if w.at(next + 1) == "la" => match w.at(next + 2) {
                    "mañana" | "madrugada" => Some((false, 3)),
                    "tarde" | "noche" => Some((true, 3)),
                    _ => None,
                },
                _ => None,
            };
            w.take(i, len);
            if let Some((pm, words)) = half {
                w.take(next, words);
                if hour.ambiguous && pm {
                    hour.time = hour.later();
                }
                hour.ambiguous = false;
            }
            return Some(hour);
        }
        let fixed = match (w.at(i), w.at(i + 1), w.at(i + 2)) {
            ("al", "mediodia", _) => Some((12, 2)),
            ("esta" | "por", "tarde", _) => Some((17, 2)),
            ("esta", "noche", _) => Some((21, 2)),
            ("por" | "en", "la", "mañana") => Some((9, 3)),
            ("por" | "en", "la", "tarde") => Some((17, 3)),
            ("por" | "en", "la", "noche") => Some((21, 3)),
            _ => None,
        };
        if let Some((hour, len)) = fixed {
            w.take(i, len);
            return hm(hour, 0).map(|time| Hour {
                time,
                ambiguous: false,
            });
        }
    }
    None
}

fn take_repeat(w: &mut Words, today: NaiveDate) -> Option<Repeat> {
    for i in 0..w.raw.len() {
        if w.matches(i, &["de", "lunes", "a", "viernes"]) {
            w.take(i, 4);
            return Some(Repeat::Weekdays(WORKWEEK));
        }
        if w.matches(i, &["entre", "semana"]) {
            w.take(i, 2);
            return Some(Repeat::Weekdays(WORKWEEK));
        }
        if matches!(w.at(i), "diario" | "diariamente") {
            w.take(i, 1);
            return Some(Repeat::Days(1));
        }
        let mut at = match w.at(i) {
            "cada" => i + 1,
            "todos" if w.at(i + 1) == "los" => i + 2,
            "todas" if w.at(i + 1) == "las" => i + 2,
            _ => continue,
        };
        let mut mask = 0u8;
        let mut end = at;
        while let Some(day) = weekday(w.at(at)) {
            mask |= 1 << day;
            end = at + 1;
            at = end + usize::from(w.at(end) == "y");
        }
        if mask != 0 {
            w.take(i, end - i);
            return Some(Repeat::Weekdays(mask));
        }
        let (n, every, end) = if let Some(every) = unit(w.at(at)) {
            (1, every, at + 1)
        } else if let Some((n, every)) = glued(w.at(at)) {
            (n, every, at + 1)
        } else if let (Some(n), Some(every)) = (amount(w.at(at)), unit(w.at(at + 1))) {
            (n, every, at + 2)
        } else {
            continue;
        };
        let repeat = match every {
            Unit::Minutes(m) => Repeat::Minutes(n * m),
            Unit::Days(d) => Repeat::Days(n * d),
            Unit::Months => Repeat::Month(today.day()),
        };
        w.take(i, end - i);
        return Some(repeat);
    }
    None
}

/// `en 20 min`, `en media hora`, `en 3 días`: an exact moment, or just a day.
fn take_relative(w: &mut Words, now: NaiveDateTime) -> Option<(NaiveDateTime, bool)> {
    for i in 0..w.raw.len() {
        let at = match w.at(i) {
            "en" => i + 1,
            "dentro" if w.at(i + 1) == "de" => i + 2,
            _ => continue,
        };
        if w.matches(at, &["media", "hora"]) {
            w.take(i, at + 2 - i);
            return Some((now + Duration::minutes(30), true));
        }
        let (n, unit, end) = if let Some((n, unit)) = glued(w.at(at)) {
            (n, unit, at + 1)
        } else if let (Some(n), Some(unit)) = (amount(w.at(at)), unit(w.at(at + 1))) {
            (n, unit, at + 2)
        } else {
            continue;
        };
        w.take(i, end - i);
        return Some(match unit {
            Unit::Minutes(m) => (now + Duration::minutes(i64::from(n * m)), true),
            Unit::Days(d) => (now + Duration::days(i64::from(n * d)), false),
            Unit::Months => (now + Months::new(n), false),
        });
    }
    None
}

/// The next `day`/`month` from `today` on.
fn coming(day: u32, month: u32, today: NaiveDate) -> Option<NaiveDate> {
    (0..=4)
        .filter_map(|n| NaiveDate::from_ymd_opt(today.year() + n, month, day))
        .find(|d| *d >= today)
}

/// A day, and whether a later week would do as well (`lunes`).
fn take_day(w: &mut Words, today: NaiveDate) -> Option<(NaiveDate, bool)> {
    for i in 0..w.raw.len() {
        if w.matches(i, &["pasado", "mañana"]) {
            w.take(i, 2);
            return Some((today + Days::new(2), false));
        }
        let of = matches!(w.before(i), "de" | "del" | "la");
        match w.at(i) {
            "hoy" if !of => {
                w.take(i, 1);
                return Some((today, false));
            }
            "mañana" if !of => {
                w.take(i, 1);
                return Some((today + Days::new(1), false));
            }
            _ => {}
        }
        let article = matches!(w.before(i), "el" | "este" | "proximo");
        let start = i - usize::from(article);
        if let Some(day) = weekday(w.at(i)).filter(|_| !of && w.before(i) != "los") {
            let ahead = (day + 7 - today.weekday().num_days_from_monday()) % 7;
            w.take(start, i + 1 - start);
            return Some((today + Days::new(u64::from(ahead)), true));
        }
        // `1/2 kilo` is not a date: it takes two digits or an article.
        if let Some((d, m)) = w.at(i).split_once('/')
            && (article || d.len() == 2 || m.len() == 2)
            && let (Ok(d), Ok(m)) = (d.parse(), m.parse())
            && let Some(date) = coming(d, m, today)
        {
            w.take(start, i + 1 - start);
            return Some((date, false));
        }
        if w.at(i + 1) == "de"
            && let Ok(d) = w.at(i).parse()
            && let Some(m) = MONTH_NAMES
                .iter()
                .zip(MONTHS)
                .position(|(full, short)| *full == w.at(i + 2) || short == w.at(i + 2))
            && let Some(date) = coming(d, m as u32 + 1, today)
        {
            w.take(start, i + 3 - start);
            return Some((date, false));
        }
    }
    None
}

/// `el 1`, `el día 15`: the day of a monthly reminder.
fn take_month_day(w: &mut Words) -> Option<u32> {
    for i in 0..w.raw.len() {
        let at = match (w.at(i), w.at(i + 1)) {
            ("el", "dia") => i + 2,
            ("el" | "dia", _) => i + 1,
            _ => continue,
        };
        if let Some(day) = w.at(at).parse().ok().filter(|d| (1..=31).contains(d)) {
            w.take(i, at + 1 - i);
            return Some(day);
        }
    }
    None
}

impl Reminder {
    pub fn parse(text: &str, now: NaiveDateTime) -> Self {
        let today = now.date();
        let mut w = Words::new(text);
        let mut repeat = take_repeat(&mut w, today);
        if let Some(Repeat::Month(_)) = repeat
            && let Some(day) = take_month_day(&mut w)
        {
            repeat = Some(Repeat::Month(day));
        }
        let hour = take_time(&mut w);
        let relative = take_relative(&mut w, now);
        let day = take_day(&mut w, today);
        let nine = hm(9, 0).unwrap_or_default();
        let time = hour.map_or(nine, Hour::usual);

        let due = if let Some((at, exact)) = relative {
            Some(match hour {
                Some(h) if !exact => at.date().and_time(h.usual()),
                _ => at,
            })
        } else if let (Some(Repeat::Minutes(n)), None, None) = (repeat, hour, day) {
            Some(now + Duration::minutes(i64::from(n)))
        } else if let (Some(repeat), None) = (repeat, day) {
            Some(match repeat {
                Repeat::Weekdays(mask) => first_weekday(mask, time, now),
                Repeat::Month(day) => first_month_day(day, time, now),
                _ => {
                    let at = today.and_time(time);
                    if at > now { at } else { at + Duration::days(1) }
                }
            })
        } else if let Some((date, weekly)) = day {
            let mut at = date.and_time(time);
            if at <= now {
                at = match hour {
                    // `hoy a las 9` said at noon.
                    Some(h) if h.ambiguous && date.and_time(h.later()) > now => {
                        date.and_time(h.later())
                    }
                    _ if weekly => at + Duration::days(7),
                    // `hoy`, with the morning gone: within the hour.
                    None => now + Duration::hours(1),
                    _ => at,
                };
            }
            Some(at)
        } else {
            hour.map(|h| {
                let mut today_at = [h.time, h.later()]
                    .into_iter()
                    .take(if h.ambiguous { 2 } else { 1 })
                    .filter(|t| !h.ambiguous || t.hour() >= 7)
                    .map(|t| today.and_time(t));
                today_at
                    .find(|at| *at > now)
                    .unwrap_or_else(|| (today + Days::new(1)).and_time(h.usual()))
            })
        };

        Self {
            title: w.title(),
            due,
            repeat,
        }
    }
}

impl Words<'_> {
    /// What is left once the date is out.
    fn title(&self) -> String {
        let mut left: Vec<usize> = (0..self.raw.len()).filter(|i| !self.used[*i]).collect();
        let is = |i: Option<&usize>, words: &[&str]| {
            i.is_some_and(|i| words.contains(&self.norm[*i].as_str()))
        };
        if is(left.first(), &["recuerdame", "recordarme", "recordar"]) {
            left.remove(0);
            if is(left.first(), &["que", "de"]) {
                left.remove(0);
            }
        }
        // Only where the date was cut out: `ir a` + `las 5` never happens, `pagar el` does.
        if self.used.iter().any(|u| *u) {
            while is(left.last(), &["el", "para", "a", "y", ""]) {
                left.pop();
            }
        }
        let words: Vec<&str> = left.iter().map(|i| self.raw[*i]).collect();
        let title = words.join(" ");
        let title = title.trim_end_matches([',', ';']);
        if title.is_empty() && !self.raw.is_empty() {
            "Recordatorio".to_string()
        } else {
            title.to_string()
        }
    }
}

/// `17:30` today, `mañana 9:00`, `vie 16:00`, `20 dic 9:00`.
pub fn moment_label(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let time = format!("{}:{:02}", at.hour(), at.minute());
    let date = at.date();
    match (date - now.date()).num_days() {
        0 => time,
        1 => format!("mañana {time}"),
        -1 => format!("ayer {time}"),
        2..=6 => {
            let day = WEEKDAYS[date.weekday().num_days_from_monday() as usize].1;
            format!("{day} {time}")
        }
        _ => format!("{} {} {time}", date.day(), MONTHS[date.month0() as usize]),
    }
}

/// When a reminder rings, and how it repeats.
pub fn when_label(due: NaiveDateTime, repeat: Option<Repeat>, now: NaiveDateTime) -> String {
    let at = moment_label(due, now);
    let time = format!("{}:{:02}", due.hour(), due.minute());
    match repeat {
        None => at,
        Some(Repeat::Minutes(n)) if n % 60 == 0 => format!("cada {} h · {at}", n / 60),
        Some(Repeat::Minutes(n)) => format!("cada {n} min · {at}"),
        Some(Repeat::Days(1)) => format!("cada día {time}"),
        Some(Repeat::Days(n)) => format!("cada {n} días · {at}"),
        Some(Repeat::Month(_)) => format!("cada mes · {at}"),
        Some(Repeat::Weekdays(WORKWEEK)) => format!("lun a vie {time}"),
        Some(Repeat::Weekdays(mask)) => {
            let days: Vec<&str> = (0..7)
                .filter(|d| mask >> d & 1 == 1)
                .map(|d| WEEKDAYS[d].1)
                .collect();
            format!("cada {} {time}", days.join(", "))
        }
    }
}

/// Unix time of a local date, for storage.
pub fn to_epoch(at: NaiveDateTime) -> i64 {
    let local = |at: &NaiveDateTime| Local.from_local_datetime(at).earliest();
    // An hour that a clock change skips: the one after it.
    local(&at)
        .or_else(|| local(&(at + Duration::hours(1))))
        .map_or(0, |at| at.timestamp())
}

pub fn from_epoch(epoch: i64) -> NaiveDateTime {
    DateTime::from_timestamp(epoch, 0)
        .unwrap_or_default()
        .with_timezone(&Local)
        .naive_local()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wednesday.
    fn now() -> NaiveDateTime {
        at("2026-12-16 17:38")
    }

    fn at(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
    }

    #[track_caller]
    fn check(text: &str, title: &str, due: &str, repeat: Option<Repeat>) {
        let due = (!due.is_empty()).then(|| at(due));
        let want = Reminder {
            title: title.into(),
            due,
            repeat,
        };
        assert_eq!(Reminder::parse(text, now()), want, "{text}");
    }

    #[test]
    fn reads_moments() {
        check(
            "llamar al banco 18:30",
            "llamar al banco",
            "2026-12-16 18:30",
            None,
        );
        check(
            "llamar al banco 17:30",
            "llamar al banco",
            "2026-12-17 17:30",
            None,
        );
        check("cena a las 8", "cena", "2026-12-16 20:00", None);
        check("junta a las 5", "junta", "2026-12-17 17:00", None);
        check("junta a las 5 am", "junta", "2026-12-17 05:00", None);
        check(
            "correr a las 6 de la mañana",
            "correr",
            "2026-12-17 06:00",
            None,
        );
        check("cita mañana a las 8", "cita", "2026-12-17 08:00", None);
        check("Mañana 5pm: dentista", "dentista", "2026-12-17 17:00", None);
        check(
            "sacar la pasta en 9 min",
            "sacar la pasta",
            "2026-12-16 17:47",
            None,
        );
        check(
            "en 2h revisar el horno",
            "revisar el horno",
            "2026-12-16 19:38",
            None,
        );
        check("pausa en media hora", "pausa", "2026-12-16 18:08", None);
        check("regar en 3 días", "regar", "2026-12-19 17:38", None);
        check("regar en 3 días a las 9", "regar", "2026-12-19 09:00", None);
        check("basura esta noche", "basura", "2026-12-16 21:00", None);
        check("pan mañana por la tarde", "pan", "2026-12-17 17:00", None);
        check("pasado mañana", "Recordatorio", "2026-12-18 09:00", None);
        check(
            "dentista el viernes 16:00",
            "dentista",
            "2026-12-18 16:00",
            None,
        );
        check("junta miércoles 18:00", "junta", "2026-12-16 18:00", None);
        check("junta el miércoles", "junta", "2026-12-23 09:00", None);
        check("regalo el 24/12", "regalo", "2026-12-24 09:00", None);
        check(
            "impuestos 2 de abril 10:00",
            "impuestos",
            "2027-04-02 10:00",
            None,
        );
        check("comprar pan hoy", "comprar pan", "2026-12-16 18:38", None);
        check(
            "recuérdame que llame a Ana a las 9",
            "llame a Ana",
            "2026-12-16 21:00",
            None,
        );
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for text in [
            "comprar 2 panes",
            "comprar 1/2 kilo",
            "ir a la tienda",
            "tarea del lunes",
            "plan de mañana",
            "leer 30 páginas",
            "pensar en la cena",
            "marcador 2:1",
            "precio 25:99",
            "ir a",
            "",
        ] {
            check(text, text, "", None);
        }
    }

    #[test]
    fn reads_repeats() {
        use Repeat::*;
        check(
            "vitaminas cada día a las 8",
            "vitaminas",
            "2026-12-17 08:00",
            Some(Days(1)),
        );
        check(
            "agua cada 2 horas",
            "agua",
            "2026-12-16 19:38",
            Some(Minutes(120)),
        );
        check(
            "estirar cada 30min",
            "estirar",
            "2026-12-16 18:08",
            Some(Minutes(30)),
        );
        check(
            "gimnasio cada lunes y jueves 19:00",
            "gimnasio",
            "2026-12-17 19:00",
            Some(Weekdays(0b1001)),
        );
        check(
            "junta todos los viernes",
            "junta",
            "2026-12-18 09:00",
            Some(Weekdays(0b1_0000)),
        );
        check(
            "bus de lunes a viernes 7:15",
            "bus",
            "2026-12-17 07:15",
            Some(Weekdays(WORKWEEK)),
        );
        check(
            "renta cada mes el 1",
            "renta",
            "2027-01-01 09:00",
            Some(Month(1)),
        );
        check(
            "revisar cada semana",
            "revisar",
            "2026-12-17 09:00",
            Some(Days(7)),
        );
    }

    #[test]
    fn repeats_skip_what_was_missed() {
        let next = |r: Repeat, due: &str, now: &str| r.next(at(due), at(now));
        assert_eq!(
            next(Repeat::Days(1), "2026-12-10 08:00", "2026-12-16 08:00"),
            at("2026-12-17 08:00")
        );
        assert_eq!(
            next(Repeat::Days(2), "2026-12-15 08:00", "2026-12-16 09:00"),
            at("2026-12-17 08:00")
        );
        assert_eq!(
            next(Repeat::Minutes(120), "2026-12-16 08:00", "2026-12-16 13:10"),
            at("2026-12-16 14:00")
        );
        assert_eq!(
            next(Repeat::Weekdays(1), "2026-12-14 09:00", "2026-12-14 09:00"),
            at("2026-12-21 09:00")
        );
        assert_eq!(
            next(Repeat::Month(31), "2027-01-31 09:00", "2027-01-31 09:00"),
            at("2027-02-28 09:00")
        );
        assert_eq!(
            next(Repeat::Month(31), "2027-02-28 09:00", "2027-02-28 09:00"),
            at("2027-03-31 09:00")
        );
        for r in [
            Repeat::Minutes(90),
            Repeat::Days(3),
            Repeat::Weekdays(WORKWEEK),
            Repeat::Month(31),
        ] {
            assert_eq!(Repeat::decode(&r.encode()), Some(r));
        }
        for bad in ["", "m0", "w0", "x3", "M40", "día"] {
            assert_eq!(Repeat::decode(bad), None);
        }
    }

    #[test]
    fn labels() {
        let label = |due: &str, r| when_label(at(due), r, now());
        assert_eq!(label("2026-12-16 18:05", None), "18:05");
        assert_eq!(label("2026-12-17 09:00", None), "mañana 9:00");
        assert_eq!(label("2026-12-18 16:00", None), "vie 16:00");
        assert_eq!(
            label("2027-01-01 09:00", Some(Repeat::Month(1))),
            "cada mes · 1 ene 9:00"
        );
        assert_eq!(
            label("2026-12-17 08:00", Some(Repeat::Days(1))),
            "cada día 8:00"
        );
        assert_eq!(
            label("2026-12-17 19:00", Some(Repeat::Weekdays(9))),
            "cada lun, jue 19:00"
        );
    }
}
