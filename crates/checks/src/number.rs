//! Figures as they stand in a sentence.

/// Whole, halves to the even neighbour: "12".
pub fn whole(value: f64) -> String {
    value.round_ties_even().to_string()
}

/// One decimal at most, halves up: "46.2", "12".
pub fn tenths(value: f64) -> String {
    ((value * 10.0).round() / 10.0).to_string()
}
