//! Meal plan rules (#191, R-13): weeks, meals, and the order they are shown in.
//!
//! A planned date is a calendar day with no time or time zone. It is stored as
//! Gregorian `YYYY-MM-DD` text and never converted to a moment, so travel and
//! daylight saving can't move a meal. Nothing here reads the clock or the
//! locale; callers pass today's date and the region's first weekday.

use chrono::{Datelike, Days, NaiveDate};
use uuid::Uuid;

/// The meals a recipe can be planned for, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Meal {
    Breakfast,
    Lunch,
    Dinner,
    Snack,
}

impl Meal {
    pub const ALL: [Meal; 4] = [Meal::Breakfast, Meal::Lunch, Meal::Dinner, Meal::Snack];

    /// The stored text.
    pub fn key(self) -> &'static str {
        match self {
            Meal::Breakfast => "breakfast",
            Meal::Lunch => "lunch",
            Meal::Dinner => "dinner",
            Meal::Snack => "snack",
        }
    }

    /// The meal with exactly this stored text.
    pub fn parse(text: &str) -> Option<Meal> {
        Self::ALL.into_iter().find(|m| m.key() == text)
    }
}

/// A date's stored text. `None` outside the years 0 to 9999, which have no
/// `YYYY-MM-DD` form.
pub fn date_text(date: NaiveDate) -> Option<String> {
    (0..=9999)
        .contains(&date.year())
        .then(|| date.format("%Y-%m-%d").to_string())
}

/// A stored date. `None` unless it is a real date written as `YYYY-MM-DD`.
pub fn parse_date(text: &str) -> Option<NaiveDate> {
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
    (date_text(date).as_deref() == Some(text)).then_some(date)
}

/// The seven dates of the week `date` is in. `first_weekday` is 1 (Sunday) to
/// 7 (Saturday), as Apple's calendars report it. `None` for another number or
/// when a day of the week has no stored form.
pub fn week_of(date: NaiveDate, first_weekday: u8) -> Option<[NaiveDate; 7]> {
    if !(1..=7).contains(&first_weekday) {
        return None;
    }
    let weekday = date.weekday().number_from_sunday();
    let back = (weekday + 7 - u32::from(first_weekday)) % 7;
    let first = date.checked_sub_days(Days::new(back.into()))?;
    let mut week = [first; 7];
    for (n, day) in (0..).zip(week.iter_mut()) {
        *day = first.checked_add_days(Days::new(n))?;
        date_text(*day)?;
    }
    Some(week)
}

/// A planned recipe as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryRef {
    pub id: Uuid,
    pub date: String,
    /// A [`Meal::key`], or text an import or a newer build wrote.
    pub meal: String,
    pub recipe: Uuid,
}

/// One day of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    pub date: NaiveDate,
    /// The four meals, always, then any other stored meal with entries.
    pub meals: Vec<MealEntries>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MealEntries {
    /// `None` for stored text that isn't one of the four.
    pub meal: Option<Meal>,
    /// The stored text.
    pub key: String,
    /// By ID, so in the order they were first planned.
    pub entries: Vec<EntryRef>,
}

/// Group entries by the given days and their meals. Entries on other days are
/// left out. The result doesn't depend on the entries' order.
pub fn by_day(dates: &[NaiveDate], entries: &[EntryRef]) -> Vec<Day> {
    let mut sorted: Vec<&EntryRef> = entries.iter().collect();
    sorted.sort_by_key(|e| e.id);
    dates
        .iter()
        .map(|&date| {
            let text = date_text(date);
            let mut meals: Vec<MealEntries> = Meal::ALL
                .into_iter()
                .map(|m| MealEntries {
                    meal: Some(m),
                    key: m.key().to_owned(),
                    entries: Vec::new(),
                })
                .collect();
            for entry in sorted.iter().filter(|e| Some(&e.date) == text.as_ref()) {
                match meals.iter_mut().find(|m| m.key == entry.meal) {
                    Some(meal) => meal.entries.push((*entry).clone()),
                    None => meals.push(MealEntries {
                        meal: None,
                        key: entry.meal.clone(),
                        entries: vec![(*entry).clone()],
                    }),
                }
            }
            meals[Meal::ALL.len()..].sort_by(|a, b| a.key.cmp(&b.key));
            Day { date, meals }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> NaiveDate {
        parse_date(text).unwrap()
    }

    fn entry(n: u128, date: &str, meal: &str) -> EntryRef {
        EntryRef {
            id: Uuid::from_u128(n),
            date: date.into(),
            meal: meal.into(),
            recipe: Uuid::from_u128(1000 + n),
        }
    }

    #[test]
    fn a_week_starts_on_the_regions_first_weekday() {
        // Wednesday 2026-12-30, in a week that spans two years.
        for (first_weekday, first) in [
            (1, "2026-12-27"),
            (2, "2026-12-28"),
            (3, "2026-12-29"),
            (4, "2026-12-30"),
            (5, "2026-12-24"),
            (6, "2026-12-25"),
            (7, "2026-12-26"),
        ] {
            let week = week_of(d("2026-12-30"), first_weekday).unwrap();
            assert_eq!(week[0], d(first), "first weekday {first_weekday}");
            assert!(week.contains(&d("2026-12-30")));
            assert!(week.windows(2).all(|w| w[0].succ_opt() == Some(w[1])));
            // Every day of a week gives the same week.
            for day in week {
                assert_eq!(week_of(day, first_weekday), Some(week));
            }
        }
        let leap = week_of(d("2028-03-01"), 1).unwrap();
        assert_eq!((leap[2], leap[3]), (d("2028-02-29"), d("2028-03-01")));
    }

    #[test]
    fn a_week_outside_the_stored_range_is_refused() {
        assert_eq!(week_of(d("2026-12-30"), 0), None);
        assert_eq!(week_of(d("2026-12-30"), 8), None);
        // 9999-12-31 is a Friday, 0000-01-01 a Saturday.
        assert_eq!(week_of(d("9999-12-31"), 1), None);
        assert_eq!(week_of(d("0000-01-01"), 1), None);
        assert_eq!(week_of(NaiveDate::MAX, 1), None);
        assert_eq!(week_of(NaiveDate::MIN, 1), None);
        assert!(week_of(d("9999-12-31"), 7).is_some());
    }

    #[test]
    fn only_real_dates_in_the_stored_form_parse() {
        assert_eq!(date_text(d("0987-01-05")).as_deref(), Some("0987-01-05"));
        for bad in [
            "",
            "2027-1-5",
            "2027-02-29",
            "2027-13-01",
            "+2027-01-05",
            "2027-01-05 ",
            "05/01/2027",
        ] {
            assert_eq!(parse_date(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn meals_have_one_stored_form() {
        assert_eq!(
            Meal::ALL.map(Meal::key),
            ["breakfast", "lunch", "dinner", "snack"]
        );
        for meal in Meal::ALL {
            assert_eq!(Meal::parse(meal.key()), Some(meal));
        }
        assert_eq!(Meal::parse("Dinner"), None);
    }

    #[test]
    fn days_group_meals_in_order_whatever_order_entries_arrive_in() {
        let mut entries = vec![
            entry(1, "2027-01-05", "dinner"),
            entry(2, "2027-01-05", "tea"),
            entry(3, "2027-01-05", "breakfast"),
            entry(4, "2027-01-05", "dinner"),
            entry(5, "2027-01-05", "Dinner"),
            entry(6, "2027-01-06", "lunch"),
            entry(7, "2027-01-09", "lunch"),
        ];
        let dates = [d("2027-01-05"), d("2027-01-06")];
        let days = by_day(&dates, &entries);
        let shown: Vec<Vec<(&str, Vec<u128>)>> = days
            .iter()
            .map(|day| {
                day.meals
                    .iter()
                    .map(|m| {
                        let ids = m.entries.iter().map(|e| e.id.as_u128()).collect();
                        (m.key.as_str(), ids)
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            shown[0],
            [
                ("breakfast", vec![3]),
                ("lunch", vec![]),
                ("dinner", vec![1, 4]),
                ("snack", vec![]),
                ("Dinner", vec![5]),
                ("tea", vec![2]),
            ]
        );
        assert_eq!(shown[1][1], ("lunch", vec![6]));
        assert_eq!(shown[1].len(), 4);
        assert_eq!(days[0].meals[4].meal, None);

        for _ in 0..entries.len() {
            entries.rotate_left(1);
            assert_eq!(by_day(&dates, &entries), days);
        }
        entries.reverse();
        assert_eq!(by_day(&dates, &entries), days);
    }
}
