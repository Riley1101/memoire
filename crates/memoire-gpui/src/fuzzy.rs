//! `fuzzy.js`: the menus' one way of matching what's typed.

/// `fuzzy.js`: the query's characters in order within the target, scoring a
/// start-of-target hit 3, a run 2 and a scattered hit 1. `None` if they aren't
/// all there.
pub fn score(query: &str, target: &str) -> Option<u32> {
    let target: Vec<char> = target.to_lowercase().chars().collect();
    let (mut score, mut from, mut run) = (0, 0, 0);
    for c in query.to_lowercase().chars() {
        let at = from + target[from..].iter().position(|&t| t == c)?;
        run = if at == from { run + 1 } else { 0 };
        score += if at == 0 {
            3
        } else if run > 0 {
            2
        } else {
            1
        };
        from = at + 1;
    }
    Some(score)
}
