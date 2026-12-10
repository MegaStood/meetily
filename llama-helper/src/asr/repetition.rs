//! Noticing when the model is stuck repeating itself.
//!
//! A speech model that loses track can write the same few words again and
//! again until it runs out of room. The detector looks at the generated
//! tokens: when their tail is one short unit repeated many times, generation
//! stops and only the first copy of the unit is kept.

/// Longest repeated unit that is looked for, in tokens.
pub const MAX_PERIOD: usize = 32;

/// The repeated stretch must hold at least this many copies of the unit ...
pub const MIN_REPEATS: usize = 5;

/// ... and at least this many tokens, so that ordinary speech such as
/// "no, no, no, no, no" is left alone.
pub const MIN_REPEATED_TOKENS: usize = 48;

/// A loop at the end of the generated tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Repetition {
    /// Length of the repeated unit in tokens.
    pub period: usize,
    /// How many full copies of the unit end the sequence.
    pub repeats: usize,
}

impl Repetition {
    /// How many tokens to keep so that the unit appears only once.
    pub fn keep(&self, total: usize) -> usize {
        total - self.period * (self.repeats - 1)
    }
}

/// How many full copies of the last `period` tokens end `tokens`.
fn copies_at_end(tokens: &[i32], period: usize) -> usize {
    if period == 0 || tokens.len() < period {
        return 0;
    }
    let unit = &tokens[tokens.len() - period..];
    tokens
        .rchunks_exact(period)
        .take_while(|chunk| *chunk == unit)
        .count()
}

/// Finds a loop at the end of `tokens`, preferring the shortest unit.
pub fn find_repetition(tokens: &[i32]) -> Option<Repetition> {
    (1..=MAX_PERIOD.min(tokens.len())).find_map(|period| {
        let repeats = copies_at_end(tokens, period);
        let enough = repeats >= MIN_REPEATS && repeats * period >= MIN_REPEATED_TOKENS;
        enough.then_some(Repetition { period, repeats })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repeated(unit: &[i32], times: usize) -> Vec<i32> {
        unit.iter()
            .copied()
            .cycle()
            .take(unit.len() * times)
            .collect()
    }

    #[test]
    fn ordinary_text_has_no_loop() {
        let tokens: Vec<i32> = (0..400).collect();
        assert_eq!(find_repetition(&tokens), None);
        assert_eq!(find_repetition(&[]), None);
    }

    #[test]
    fn a_short_emphasis_is_left_alone() {
        // "no no no no no no": six copies of one token is speech, not a loop.
        let mut tokens: Vec<i32> = (100..140).collect();
        tokens.extend(repeated(&[7], 6));
        assert_eq!(find_repetition(&tokens), None);

        // A ten-token phrase said four times in a row is still accepted.
        let mut tokens: Vec<i32> = (100..140).collect();
        tokens.extend(repeated(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 4));
        assert_eq!(find_repetition(&tokens), None);
    }

    #[test]
    fn a_single_token_loop_is_found() {
        let mut tokens: Vec<i32> = (100..120).collect();
        tokens.extend(repeated(&[7], MIN_REPEATED_TOKENS));
        assert_eq!(
            find_repetition(&tokens),
            Some(Repetition {
                period: 1,
                repeats: MIN_REPEATED_TOKENS
            })
        );
    }

    #[test]
    fn a_phrase_loop_is_found_and_cut_back_to_one_copy() {
        let unit = [11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22];
        let mut tokens: Vec<i32> = (100..130).collect();
        tokens.extend(repeated(&unit, 5));
        let found = find_repetition(&tokens).expect("loop");
        assert_eq!(
            found,
            Repetition {
                period: 12,
                repeats: 5
            }
        );
        let kept = &tokens[..found.keep(tokens.len())];
        assert_eq!(kept.len(), 30 + 12);
        assert_eq!(&kept[30..], &unit);
    }

    #[test]
    fn the_shortest_unit_is_reported() {
        // 1 2 1 2 ... is periodic with 2, 4, 6, ...; the unit is 2 tokens.
        let tokens = repeated(&[1, 2], 40);
        assert_eq!(find_repetition(&tokens).map(|found| found.period), Some(2));
    }

    #[test]
    fn a_loop_must_reach_the_end() {
        let mut tokens = repeated(&[5, 6, 7], 30);
        tokens.extend(200..230);
        assert_eq!(find_repetition(&tokens), None);
    }

    #[test]
    fn units_longer_than_the_limit_are_not_searched() {
        let unit: Vec<i32> = (0..(MAX_PERIOD as i32 + 1)).collect();
        assert_eq!(find_repetition(&repeated(&unit, 8)), None);
    }
}
