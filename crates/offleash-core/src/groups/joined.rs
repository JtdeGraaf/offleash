//! Puts the groups of several reviews together, such as the backend and the frontend of one ticket.

use crate::groups::GroupKind;

/// A group of one of the reviews, both by their place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupPlace {
    pub review: usize,
    pub group: usize,
}

/// Groups with the same title are one, in the order of the reviews. What says little without the code comes after all
/// code, just as in one review. The groups of a single review stay as they are.
pub fn join_groups(reviews: &[Vec<(GroupKind, &str)>]) -> Vec<Vec<GroupPlace>> {
    let mut joined: Vec<(GroupKind, &str, Vec<GroupPlace>)> = Vec::new();
    for (review, groups) in reviews.iter().enumerate() {
        for (group, &(kind, title)) in groups.iter().enumerate() {
            let place = GroupPlace { review, group };
            let same = joined.iter_mut().find(|(other_kind, other_title, places)| {
                let is_same_kind = kind_to_read(*other_kind) == kind_to_read(kind);
                let has_review = places.iter().any(|place| place.review == review);
                is_same_kind && *other_title == title && !has_review
            });
            match same {
                Some((_, _, places)) => places.push(place),
                None => joined.push((kind, title, vec![place])),
            }
        }
    }
    if reviews.len() > 1 {
        joined.sort_by_key(|(kind, _, _)| kind_to_read(*kind));
    }
    joined.into_iter().map(|(_, _, places)| places).collect()
}

/// Code is code, whoever put it together.
fn kind_to_read(kind: GroupKind) -> GroupKind {
    match kind {
        GroupKind::Arranged => GroupKind::Code,
        other => other,
    }
}
