use gpui_kit::Context;
use gpui_kit::component::diff::{DiffLinePosition, DiffSide, DiffState};
use offleash_core::comments::Side;

/// To another change, group or tab.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

pub fn diff_side(side: Side) -> DiffSide {
    match side {
        Side::Old => DiffSide::Original,
        Side::New => DiffSide::Modified,
    }
}

/// Shows some code above the line as well, as far as the diff has it.
pub fn jump_to_line(
    diff: &mut DiffState,
    line: &DiffLinePosition,
    lines_above: usize,
    cx: &mut Context<DiffState>,
) {
    let first_line = line.line().saturating_sub(lines_above).max(1);
    let top = (first_line..=line.line())
        .map(|number| DiffLinePosition::new(line.path().clone(), line.side(), number))
        .find(|position| diff.has_line(position));
    if let Some(top) = top {
        // Unfolds the line itself. The lines above it can be in sight while it is not.
        diff.scroll_to_line(line.clone(), cx);
        diff.scroll_to_line(top, cx);
    }
}
