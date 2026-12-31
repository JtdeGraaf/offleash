use std::time::{Duration, SystemTime};

const DAY: i64 = 24 * 60 * 60;

/// Reads a moment such as `2026-01-03T10:00:00.123+02:00`. Null when it is written in another way.
pub(super) fn read_moment(text: &str) -> Option<SystemTime> {
    let (date, rest) = text.split_once('T')?;
    let clock = rest.get(..8)?;
    let after =
        rest[8..].trim_start_matches(|letter: char| letter == '.' || letter.is_ascii_digit());
    let ahead = match after.as_bytes() {
        [b'Z'] => 0,
        [sign @ (b'+' | b'-'), ..] => {
            let (hours, minutes) = after[1..].split_once(':')?;
            let seconds = read_number(hours)? * 3600 + read_number(minutes)? * 60;
            if *sign == b'+' { seconds } else { -seconds }
        }
        _ => return None,
    };
    let [year, month, day] = read_three(date, '-')?;
    let [hour, minute, second] = read_three(clock, ':')?;
    if !(1970..10_000).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let seconds = count_days(year, month, day) * DAY + hour * 3600 + minute * 60 + second - ahead;
    let seconds = u64::try_from(seconds).ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
}

fn read_number(text: &str) -> Option<i64> {
    let is_number = text.bytes().all(|letter| letter.is_ascii_digit());
    is_number.then(|| text.parse().ok())?
}

fn read_three(text: &str, between: char) -> Option<[i64; 3]> {
    let numbers: Option<Vec<i64>> = text.split(between).map(read_number).collect();
    numbers?.try_into().ok()
}

/// Since 1970. A year starts in March here, so the day that is not always there comes last.
fn count_days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month < 3 { year - 1 } else { year };
    let months_since_march = (month + 9) % 12;
    let days_before_month = (153 * months_since_march + 2) / 5;
    let leap_days = year / 4 - year / 100 + year / 400;
    // The first of March of year 0 is this long before 1970.
    year * 365 + leap_days + days_before_month + day - 1 - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_read_in_every_time_zone() {
        let seconds = |text| {
            let moment = read_moment(text)?;
            Some(
                moment
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_secs(),
            )
        };

        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds("2024-02-29T12:00:00Z"), Some(1_709_208_000));
        assert_eq!(
            seconds("2026-01-03T10:00:00.123456+00:00"),
            Some(1_767_434_400)
        );
        assert_eq!(seconds("2026-01-03T12:30:00+02:30"), Some(1_767_434_400));
        assert_eq!(seconds("2026-01-03T05:00:00-05:00"), Some(1_767_434_400));
        for wrong in [
            "",
            "yesterday",
            "2026-01-03",
            "2026-13-03T10:00:00Z",
            "2026-01-03T10:00:00",
        ] {
            assert_eq!(seconds(wrong), None, "{wrong}");
        }
    }
}
