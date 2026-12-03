//! Command line of the app: only the elevated hand-off (`--elevated-child --original-sid <SID>`).

use pcclean_core::elevation::different_account;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub elevated_child: bool,
    pub original_sid: Option<String>,
}

/// Unknown arguments are ignored (a GUI has nowhere to print an error).
pub fn parse(args: &[String]) -> Launch {
    let mut l = Launch::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.to_ascii_lowercase().as_str() {
            "--elevated-child" => l.elevated_child = true,
            "--original-sid" => l.original_sid = it.next().cloned(),
            _ => {}
        }
    }
    l
}

/// Arguments for the elevated copy of the app.
pub fn elevated_args(sid: Option<&str>) -> Vec<String> {
    vec![
        "--elevated-child".into(),
        "--original-sid".into(),
        sid.unwrap_or_default().into(),
    ]
}

/// Why this window must not run anything, if the elevated copy runs as another account.
pub fn blocked_message(launch: &Launch, current_sid: Option<&str>) -> Option<String> {
    different_account(launch.elevated_child, launch.original_sid.as_deref(), current_sid).then(|| {
        "The administrator window runs as a different account than the one that started PcClean. \
         Per-user folders would point at the wrong profile, so nothing will be done. Close this \
         window and run PcClean from an account that is itself an administrator."
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parses_the_elevated_hand_off_and_ignores_the_rest() {
        assert_eq!(parse(&s(&[])), Launch::default());
        let l = parse(&s(&[
            "--whatever",
            "--Elevated-Child",
            "--original-sid",
            "S-1-5-21-1",
        ]));
        assert!(l.elevated_child);
        assert_eq!(l.original_sid.as_deref(), Some("S-1-5-21-1"));
        assert_eq!(parse(&s(&["--original-sid"])).original_sid, None);
    }

    #[test]
    fn elevated_args_round_trip_through_parse() {
        let l = parse(&elevated_args(Some("S-1-5-21-7")));
        assert!(l.elevated_child);
        assert_eq!(l.original_sid.as_deref(), Some("S-1-5-21-7"));
    }

    #[test]
    fn blocks_only_an_elevated_copy_running_as_another_account() {
        let child = parse(&elevated_args(Some("S-1-5-21-1")));
        assert!(blocked_message(&child, Some("S-1-5-21-2")).is_some());
        assert!(blocked_message(&child, Some("S-1-5-21-1")).is_none());
        assert!(blocked_message(&Launch::default(), Some("S-1-5-21-2")).is_none());
        // An unknown original SID (the parent could not read its own) does not block.
        assert!(blocked_message(&parse(&elevated_args(None)), Some("S-1-5-21-2")).is_none());
    }
}
