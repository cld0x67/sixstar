//! The key and the list every launcher is built with.
//!
//! `SIXSTAR_TEST_KEY=<public key>` at build time puts another key in, for a build that is tried
//! against lists of its own; an optimised build refuses to compile with it. A package is built with
//! `SIXSTAR_RELEASE=1`, which also refuses a list that still names placeholder files.

pub(super) const LIST: &str = include_str!("built-in.json");

pub(super) const KEY: &str = match TEST_KEY {
    Some(key) => key,
    None => MAKER_KEY,
};

/// Once a list has named a `next_key`, the launchers built after it carry that key here.
const MAKER_KEY: &str = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";

const TEST_KEY: Option<&str> = option_env!("SIXSTAR_TEST_KEY");

const PACKAGE: bool = option_env!("SIXSTAR_RELEASE").is_some();

const _: () = {
    assert!(
        TEST_KEY.is_none() || (cfg!(debug_assertions) && !PACKAGE),
        "this build carries the maker's key: unset SIXSTAR_TEST_KEY"
    );
    assert!(
        !PACKAGE || !holds(LIST.as_bytes(), b"//placeholder.invalid/"),
        "the built-in list still names placeholder files"
    );
};

const fn holds(text: &[u8], piece: &[u8]) -> bool {
    let mut rest = text;
    while let Some((start, _)) = rest.split_at_checked(piece.len()) {
        let mut same = 0;
        while same < piece.len() && start[same] == piece[same] {
            same += 1;
        }
        if same == piece.len() {
            return true;
        }
        (_, rest) = rest.split_at(1);
    }
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn key_is_the_public_half_the_maker_gave() {
        let key = "RWSZwDJk0FKRKeOBNYzU5v6BJ5kQqff5l7X8W8pV6bH9y5nfC7BLWVby";
        assert_eq!(super::MAKER_KEY, key);
    }
}
