//! The history window's list: which files are screenshots, how they are
//! grouped by day and labelled, and search (HI-02, HI-13, HI-14).

/// A calendar day in local time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Day {
    pub const fn new(year: i32, month: u32, day: u32) -> Self {
        Self { year, month, day }
    }

    /// Days since 1970-01-01 (proleptic Gregorian calendar).
    pub fn ordinal(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// 0 is Monday.
    pub fn weekday(self) -> usize {
        // 1970-01-01 was a Thursday.
        (self.ordinal() + 3).rem_euclid(7) as usize
    }
}

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The heading of a day: Today, Yesterday, a weekday within the last
/// week, otherwise the date (with the year when it is not this year).
pub fn day_label(day: Day, today: Day) -> String {
    let ago = today.ordinal() - day.ordinal();
    match ago {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        2..=6 => WEEKDAYS[day.weekday()].to_owned(),
        _ => {
            let month = MONTHS
                .get(day.month.saturating_sub(1) as usize)
                .copied()
                .unwrap_or("");
            if day.year == today.year {
                format!("{} {month}", day.day)
            } else {
                format!("{} {month} {}", day.day, day.year)
            }
        }
    }
}

/// Whether a file in the save folder is a screenshot to list: a visible
/// PNG, JPEG or WebP file, not a half-written one.
pub fn is_image_name(name: &str) -> bool {
    if name.starts_with('.') || name.ends_with(".part") {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// Search: every word of `query` appears in `name`, ignoring case.
pub fn matches(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    query
        .split_whitespace()
        .all(|w| name.contains(&w.to_lowercase()))
}

/// One listed file: what the window needs to sort and group it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry<T> {
    pub item: T,
    /// Modification time, seconds since the epoch.
    pub modified: i64,
    pub day: Day,
}

/// Newest first, in groups of one day each, labelled.
pub fn group_by_day<T>(mut entries: Vec<Entry<T>>, today: Day) -> Vec<(String, Vec<T>)> {
    entries.sort_by_key(|e| std::cmp::Reverse(e.modified));
    let mut groups: Vec<(Day, Vec<T>)> = Vec::new();
    for e in entries {
        match groups.last_mut() {
            Some((day, items)) if *day == e.day => items.push(e.item),
            _ => groups.push((e.day, vec![e.item])),
        }
    }
    groups
        .into_iter()
        .map(|(day, items)| (day_label(day, today), items))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinals_and_weekdays() {
        assert_eq!(Day::new(1970, 1, 1).ordinal(), 0);
        assert_eq!(Day::new(2000, 3, 1).ordinal(), 11_017);
        // 2026-12-09 is a Wednesday.
        assert_eq!(WEEKDAYS[Day::new(2026, 12, 9).weekday()], "Wednesday");
        assert_eq!(
            Day::new(2027, 1, 1).ordinal() - Day::new(2026, 12, 31).ordinal(),
            1
        );
    }

    #[test]
    fn labels() {
        let today = Day::new(2026, 12, 9);
        assert_eq!(day_label(today, today), "Today");
        assert_eq!(day_label(Day::new(2026, 12, 8), today), "Yesterday");
        assert_eq!(day_label(Day::new(2026, 12, 5), today), "Saturday");
        assert_eq!(day_label(Day::new(2026, 12, 2), today), "2 December");
        assert_eq!(day_label(Day::new(2025, 12, 31), today), "31 December 2025");
        assert_eq!(
            day_label(Day::new(2026, 12, 31), Day::new(2027, 1, 1)),
            "Yesterday"
        );
    }

    #[test]
    fn image_names() {
        assert!(is_image_name("Screenshot from 2026-12-09 10-00-00.png"));
        assert!(is_image_name("a.JPG"));
        assert!(is_image_name("b.webp"));
        assert!(!is_image_name(".hidden.png"));
        assert!(!is_image_name(".Screenshot.png.part"));
        assert!(!is_image_name("notes.txt"));
    }

    #[test]
    fn search() {
        assert!(matches("Screenshot from 2026-12-09.png", "12-09 screen"));
        assert!(!matches("Screenshot from 2026-12-09.png", "11-21"));
        assert!(matches("anything", "  "));
    }

    #[test]
    fn groups_newest_first() {
        let today = Day::new(2026, 12, 9);
        let e = |item: &'static str, modified: i64, day: Day| Entry {
            item,
            modified,
            day,
        };
        let groups = group_by_day(
            vec![
                e("old", 10, Day::new(2026, 12, 8)),
                e("new", 30, today),
                e("mid", 20, today),
            ],
            today,
        );
        assert_eq!(
            groups,
            vec![
                ("Today".to_owned(), vec!["new", "mid"]),
                ("Yesterday".to_owned(), vec!["old"]),
            ]
        );
    }
}
