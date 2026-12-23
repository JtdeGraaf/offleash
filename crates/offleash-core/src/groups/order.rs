//! Puts groups, and the files in a group, in an order to read: what uses something comes before it.

use std::collections::BTreeMap;

/// How strongly each one uses each other one, by number.
pub(super) type Uses = BTreeMap<(usize, usize), f64>;

/// Takes the one the waiting ones use least, again and again. Stays on one side, such as the frontend, until it
/// is done, and starts with a side that `starts_first` picks. `pull_of_last` is how much rather it goes on with something
/// the last one uses.
pub(super) fn put_in_order(
    names: &[&str],
    sides: &[&str],
    starts_first: impl Fn(&str) -> bool,
    uses: &Uses,
    pull_of_last: f64,
) -> Vec<usize> {
    let strength = |from: usize, to: usize| uses.get(&(from, to)).copied().unwrap_or_default();
    let mut waiting: Vec<usize> = (0..names.len()).collect();
    let mut order: Vec<usize> = Vec::new();
    while !waiting.is_empty() {
        let last = order.last().copied();
        let is_preferred = |number: usize| match last {
            Some(last) => sides[number] == sides[last],
            None => starts_first(sides[number]),
        };
        let score = |number: usize| {
            let others = waiting.iter().filter(|&&other| other != number);
            let (used, using) = others.fold((0., 0.), |(used, using), &other| {
                (
                    used + strength(other, number),
                    using + strength(number, other),
                )
            });
            let is_used_more = if used + using > 0. {
                (used - using) / (used + using)
            } else {
                0.
            };
            let is_next = last.is_some_and(|last| strength(last, number) > 0.);
            is_used_more - if is_next { pull_of_last } else { 0. }
        };
        let has_preferred = waiting.iter().any(|&number| is_preferred(number));
        let next = waiting
            .iter()
            .copied()
            .filter(|&number| !has_preferred || is_preferred(number))
            .min_by(|&one, &other| {
                score(one)
                    .total_cmp(&score(other))
                    .then(names[one].cmp(names[other]))
            });
        let Some(next) = next else {
            break;
        };
        waiting.retain(|&number| number != next);
        order.push(next);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callers_come_first_and_one_side_is_finished_before_the_next() {
        let names = ["store", "screen", "service", "button"];
        let sides = ["frontend", "frontend", "backend", "frontend"];
        let uses = Uses::from([((1, 0), 1.), ((1, 3), 1.), ((3, 0), 1.), ((0, 2), 1.)]);

        let order = put_in_order(&names, &sides, |side| side == "frontend", &uses, 0.25);

        assert_eq!(order, [1, 3, 0, 2]);
    }

    #[test]
    fn a_circle_still_gets_an_order() {
        let uses = Uses::from([((0, 1), 1.), ((1, 0), 1.)]);

        let order = put_in_order(&["b", "a"], &["", ""], |_| false, &uses, 0.25);

        assert_eq!(order, [1, 0]);
    }
}
