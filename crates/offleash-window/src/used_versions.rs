//! Tells with which version of a program something was made, when that explains what the user sees.

use offleash_core::rendering::UsedVersions;
use offleash_core::running::progress::Sides;
use offleash_core::running::versions::UsedVersion;
use rust_i18n::t;

/// Null for a side with nothing to tell.
pub fn tell_versions(versions: &UsedVersions) -> Sides<Option<String>> {
    let Sides { before, now } = versions;
    // Such as when the project itself goes to another version.
    let differs = matches!((before, now), (Some(before), Some(now)) if before.used != now.used);
    let tell = |version: &Option<UsedVersion>| {
        let UsedVersion { name, needed, used } = version.as_ref()?;
        if version.as_ref()?.is_as_needed() {
            return differs
                .then(|| t!("used_version.with", program = name, used = used).to_string());
        }
        Some(
            t!(
                "used_version.other",
                program = name,
                needed = needed,
                used = used
            )
            .to_string(),
        )
    };
    Sides {
        before: tell(before),
        now: tell(now),
    }
}
