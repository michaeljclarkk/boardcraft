//! The five-field UTC cron expression Hangfire stores for a recurring job.
//! It supports `*`, numbers, ranges, lists and steps, and the standard
//! day-of-month/day-of-week OR rule. No second field and no aliases: the
//! reference registers minute schedules as `* * * * *`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MINUTES_TO_SEARCH: i64 = 5 * 366 * 24 * 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cron {
    expression: String,
    minutes: [bool; 60],
    hours: [bool; 24],
    days: [bool; 32],
    months: [bool; 13],
    weekdays: [bool; 7],
    day_of_month_restricted: bool,
    day_of_week_restricted: bool,
}

impl Cron {
    pub fn parse(expression: &str) -> Result<Self, String> {
        let fields: Vec<_> = expression.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(format!(
                "a cron expression needs five fields, got {}",
                fields.len()
            ));
        }
        let mut minutes = [false; 60];
        for value in parse_values(fields[0], 0, 59)? {
            minutes[value as usize] = true;
        }
        let mut hours = [false; 24];
        for value in parse_values(fields[1], 0, 23)? {
            hours[value as usize] = true;
        }
        let mut days = [false; 32];
        for value in parse_values(fields[2], 1, 31)? {
            days[value as usize] = true;
        }
        let mut months = [false; 13];
        for value in parse_values(fields[3], 1, 12)? {
            months[value as usize] = true;
        }
        let mut weekdays = [false; 7];
        for value in parse_values(fields[4], 0, 7)? {
            weekdays[(value % 7) as usize] = true;
        }
        Ok(Self {
            expression: fields.join(" "),
            minutes,
            hours,
            days,
            months,
            weekdays,
            day_of_month_restricted: fields[2] != "*",
            day_of_week_restricted: fields[4] != "*",
        })
    }

    pub fn expression(&self) -> &str {
        &self.expression
    }

    /// The first matching minute strictly after `after`.
    pub fn next_after(&self, after: SystemTime) -> Option<SystemTime> {
        let seconds = after.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        let mut minute = seconds.div_euclid(60) + 1;
        let limit = minute + MINUTES_TO_SEARCH;
        while minute < limit {
            let instant = minute * 60;
            if self.matches(instant) {
                return UNIX_EPOCH.checked_add(Duration::from_secs(instant as u64));
            }
            minute += 1;
        }
        None
    }

    fn matches(&self, seconds: i64) -> bool {
        let days = seconds.div_euclid(86_400);
        let second_of_day = seconds.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        if !(1970..=9999).contains(&year) {
            return false;
        }
        let weekday = (days + 4).rem_euclid(7) as usize;
        let day_of_month = self.days[day as usize];
        let day_of_week = self.weekdays[weekday];
        let day_matches = if self.day_of_month_restricted && self.day_of_week_restricted {
            day_of_month || day_of_week
        } else {
            day_of_month && day_of_week
        };
        self.minutes[(second_of_day / 60 % 60) as usize]
            && self.hours[(second_of_day / 3600) as usize]
            && self.months[month as usize]
            && day_matches
    }
}

fn parse_values(spec: &str, minimum: u32, maximum: u32) -> Result<Vec<u32>, String> {
    if spec.is_empty() {
        return Err("empty cron field".into());
    }
    let mut values = Vec::new();
    for part in spec.split(',') {
        if part.is_empty() {
            return Err(format!("empty entry in cron field '{spec}'"));
        }
        let (base, step) = match part.split_once('/') {
            Some((base, step)) => (
                base,
                step.parse::<u32>()
                    .map_err(|_| format!("invalid step in cron field '{part}'"))?,
            ),
            None => (part, 1),
        };
        if step == 0 {
            return Err(format!("zero step in cron field '{part}'"));
        }
        let (start, end) = if base == "*" {
            (minimum, maximum)
        } else if let Some((start, end)) = base.split_once('-') {
            (
                number(start, minimum, maximum)?,
                number(end, minimum, maximum)?,
            )
        } else {
            let value = number(base, minimum, maximum)?;
            (value, if part.contains('/') { maximum } else { value })
        };
        if start > end {
            return Err(format!("reversed range in cron field '{part}'"));
        }
        let mut value = start;
        while value <= end {
            values.push(value);
            value += step;
        }
    }
    values.sort_unstable();
    values.dedup();
    Ok(values)
}

fn number(value: &str, minimum: u32, maximum: u32) -> Result<u32, String> {
    let value = value
        .parse::<u32>()
        .map_err(|_| format!("invalid number '{value}' in cron field"))?;
    if !(minimum..=maximum).contains(&value) {
        return Err(format!(
            "cron value {value} is outside {minimum}..={maximum}"
        ));
    }
    Ok(value)
}

/// Gregorian date for a day count since 1970-01-01 (Howard Hinnant's civil
/// calendar algorithm). Kept here so the scheduler does not pull a date crate
/// into the workspace for five fields.
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i64, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> SystemTime {
        let days = days_from_civil(year, month, day);
        UNIX_EPOCH
            + Duration::from_secs(
                (days * 86_400
                    + i64::from(hour) * 3_600
                    + i64::from(minute) * 60
                    + i64::from(second)) as u64,
            )
    }

    fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
        let year = year - i64::from(month <= 2);
        let era = if year >= 0 { year } else { year - 399 } / 400;
        let year_of_era = year - era * 400;
        let month_prime = if month > 2 {
            i64::from(month) - 3
        } else {
            i64::from(month) + 9
        };
        let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146_097 + day_of_era - 719_468
    }

    #[test]
    fn minutely_runs_at_the_next_minute() {
        let cron = Cron::parse("* * * * *").unwrap();
        assert_eq!(
            cron.next_after(at(2026, 12, 4, 15, 30, 10)),
            Some(at(2026, 12, 4, 15, 31, 0))
        );
    }

    #[test]
    fn hourly_daily_and_weekday_schedules_advance() {
        let hourly = Cron::parse("0 * * * *").unwrap();
        assert_eq!(
            hourly.next_after(at(2026, 12, 4, 15, 30, 10)),
            Some(at(2026, 12, 4, 16, 0, 0))
        );

        let daily = Cron::parse("0 9 * * *").unwrap();
        assert_eq!(
            daily.next_after(at(2026, 12, 4, 9, 0, 30)),
            Some(at(2026, 12, 5, 9, 0, 0))
        );

        // 2026-12-04 is a Friday; the next weekday 09:00 is Monday.
        let weekdays = Cron::parse("0 9 * * 1-5").unwrap();
        assert_eq!(
            weekdays.next_after(at(2026, 12, 4, 9, 0, 0)),
            Some(at(2026, 12, 7, 9, 0, 0))
        );
    }

    #[test]
    fn lists_ranges_and_steps_match() {
        let cron = Cron::parse("*/15 8-10 * * *").unwrap();
        assert_eq!(
            cron.next_after(at(2026, 12, 4, 8, 7, 0)),
            Some(at(2026, 12, 4, 8, 15, 0))
        );
        assert_eq!(
            cron.next_after(at(2026, 12, 4, 10, 45, 0)),
            Some(at(2026, 12, 5, 8, 0, 0))
        );

        let list = Cron::parse("5,35 1 * * *").unwrap();
        assert_eq!(
            list.next_after(at(2026, 12, 4, 1, 6, 0)),
            Some(at(2026, 12, 4, 1, 35, 0))
        );
    }

    #[test]
    fn restricted_day_of_month_and_weekday_use_or_semantics() {
        // The first of the month or any Monday, at midnight.
        let cron = Cron::parse("0 0 1 * 1").unwrap();
        // 2026-12-04 is Friday; Monday is the 7th, before the 1st of January.
        assert_eq!(
            cron.next_after(at(2026, 12, 4, 0, 0, 0)),
            Some(at(2026, 12, 7, 0, 0, 0))
        );
        assert_eq!(
            cron.next_after(at(2026, 12, 31, 23, 59, 0)),
            Some(at(2027, 1, 1, 0, 0, 0))
        );
    }

    #[test]
    fn weekday_seven_means_sunday_and_invalid_expressions_are_rejected() {
        let sunday = Cron::parse("0 9 * * 7").unwrap();
        assert_eq!(
            sunday.next_after(at(2026, 12, 4, 9, 0, 0)),
            Some(at(2026, 12, 6, 9, 0, 0))
        );
        assert!(Cron::parse("* * * *").is_err());
        assert!(Cron::parse("60 * * * *").is_err());
        assert!(Cron::parse("*/0 * * * *").is_err());
        assert!(Cron::parse("10-1 * * * *").is_err());
        assert!(Cron::parse("@minutely").is_err());
    }

    #[test]
    fn leap_day_is_found() {
        let cron = Cron::parse("0 0 29 2 *").unwrap();
        // 2027 and 2028 are not leap years; 2028 is.
        assert_eq!(
            cron.next_after(at(2026, 3, 1, 0, 0, 0)),
            Some(at(2028, 2, 29, 0, 0, 0))
        );
    }
}
