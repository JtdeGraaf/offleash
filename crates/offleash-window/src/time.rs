use std::time::SystemTime;

use gpui_kit::SharedString;
use rust_i18n::t;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

pub fn text_for_age(moment: Option<SystemTime>, now: SystemTime) -> SharedString {
    let Some(moment) = moment else {
        return t!("time.unknown").to_string().into();
    };
    // A clock that was set back makes a moment lie in the future.
    let seconds = now.duration_since(moment).map_or(0, |age| age.as_secs());
    let text = match seconds {
        0..MINUTE => t!("time.now"),
        MINUTE..HOUR => t!("time.minutes", count = seconds / MINUTE),
        HOUR..DAY => t!("time.hours", count = seconds / HOUR),
        _ => t!("time.days", count = seconds / DAY),
    };
    text.to_string().into()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn says_how_long_ago_something_was() {
        let now = SystemTime::now();
        let text = |seconds| text_for_age(Some(now - Duration::from_secs(seconds)), now);

        assert_eq!(text(59), "just now");
        assert_eq!(text(60), "1 min ago");
        assert_eq!(text(HOUR), "1 h ago");
        assert_eq!(text(3 * DAY - 1), "2 d ago");
        assert_eq!(
            text_for_age(Some(now + Duration::from_secs(5)), now),
            "just now"
        );
        assert_eq!(text_for_age(None, now), "unknown");
    }
}
