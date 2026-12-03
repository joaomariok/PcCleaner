//! Which steps run (--skip / --only) and presets.

use crate::ctx::Options;
use crate::steps::{ADMIN_STEPS, STEP_NAMES};

/// Parses comma-separated step names (case-insensitive). Unknown names are an error.
pub fn parse_step_list(values: &[String], param: &str) -> Result<Vec<&'static str>, String> {
    let mut out: Vec<&'static str> = Vec::new();
    for v in values {
        for part in v.split(',') {
            let n = part.trim();
            if n.is_empty() {
                continue;
            }
            let Some(m) = STEP_NAMES.iter().find(|s| s.eq_ignore_ascii_case(n)) else {
                return Err(format!(
                    "Unknown step '{n}' in --{param}. Valid: {}",
                    STEP_NAMES.join(", ")
                ));
            };
            if !out.contains(m) {
                out.push(m);
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub skip: Vec<&'static str>,
    pub only: Vec<&'static str>,
}

impl Selection {
    pub fn new(skip: Vec<&'static str>, only: Vec<&'static str>) -> Result<Self, String> {
        if !skip.is_empty() && !only.is_empty() {
            return Err("Use either --skip or --only, not both.".into());
        }
        Ok(Selection { skip, only })
    }

    pub fn runs(&self, step: &str) -> bool {
        if self.only.is_empty() {
            !self.skip.contains(&step)
        } else {
            self.only.contains(&step)
        }
    }

    /// Steps that will not run, in run order.
    pub fn not_run(&self) -> Vec<&'static str> {
        STEP_NAMES.iter().copied().filter(|s| !self.runs(s)).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// Standard minus the admin-only steps and DISM: runs without a UAC prompt.
    Quick,
    /// Exactly the script's defaults.
    Standard,
    /// Standard plus the DeepClean variants, GPU shader caches and the browser / app / thumbnail caches.
    Deep,
}

impl Preset {
    pub fn parse(s: &str) -> Option<Preset> {
        match s.to_ascii_lowercase().as_str() {
            "quick" => Some(Preset::Quick),
            "standard" => Some(Preset::Standard),
            "deep" => Some(Preset::Deep),
            _ => None,
        }
    }

    /// Applies the preset. Risky opt-ins (Downloads, previous Windows, WSL compaction) and the user's
    /// custom folders are never switched on by a preset. Returns true when the preset needs no
    /// administrator rights.
    pub fn apply(self, opts: &mut Options, skip: &mut Vec<&'static str>) -> bool {
        match self {
            Preset::Quick => {
                for s in ADMIN_STEPS {
                    if !skip.contains(&s) {
                        skip.push(s);
                    }
                }
                true
            }
            Preset::Standard => false,
            Preset::Deep => {
                opts.deep_clean = true;
                opts.shader_cache = true;
                opts.browser_cache = true;
                opts.app_cache = true;
                opts.thumbnails = true;
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Vec<String> {
        vec![v.to_string()]
    }

    #[test]
    fn parses_comma_lists_case_insensitively() {
        assert_eq!(
            parse_step_list(&s("dism, WSL,Dism"), "skip").unwrap(),
            vec!["Dism", "Wsl"]
        );
        assert_eq!(
            parse_step_list(&["Npm".into(), "cargo".into()], "only").unwrap(),
            vec!["Npm", "Cargo"]
        );
    }

    #[test]
    fn unknown_step_is_an_error() {
        let e = parse_step_list(&s("Npm,Nope"), "only").unwrap_err();
        assert!(e.contains("Unknown step 'Nope' in --only"));
    }

    #[test]
    fn skip_and_only_cannot_be_combined() {
        assert!(Selection::new(vec!["Dism"], vec!["Npm"]).is_err());
    }

    #[test]
    fn only_and_skip_select_steps() {
        let only = Selection::new(vec![], vec!["Npm", "Cargo"]).unwrap();
        assert!(only.runs("Npm") && only.runs("Cargo") && !only.runs("Temp"));
        assert_eq!(only.not_run().len(), 27);
        let skip = Selection::new(vec!["Dism"], vec![]).unwrap();
        assert!(!skip.runs("Dism") && skip.runs("Temp"));
        assert_eq!(skip.not_run(), vec!["Dism"]);
    }

    #[test]
    fn presets_never_enable_risky_opt_ins() {
        for p in [Preset::Quick, Preset::Standard, Preset::Deep] {
            let mut o = Options::default();
            let mut skip = Vec::new();
            p.apply(&mut o, &mut skip);
            assert!(
                !o.downloads && !o.remove_previous_windows && !o.compact_wsl && !o.custom_folders && !o.apply,
                "{p:?}"
            );
        }
    }

    #[test]
    fn quick_skips_admin_steps_and_needs_no_admin() {
        let mut o = Options::default();
        let mut skip = vec!["Npm"];
        assert!(Preset::Quick.apply(&mut o, &mut skip));
        for s in ADMIN_STEPS {
            assert!(skip.contains(&s));
        }
        assert!(skip.contains(&"Npm"));
    }

    #[test]
    fn deep_adds_deep_clean_shader_and_app_caches() {
        let mut o = Options::default();
        assert!(!Preset::Deep.apply(&mut o, &mut Vec::new()));
        assert!(o.deep_clean && o.shader_cache && o.browser_cache && o.app_cache && o.thumbnails);
        for p in [Preset::Quick, Preset::Standard] {
            let mut std_opts = Options::default();
            p.apply(&mut std_opts, &mut Vec::new());
            assert!(
                !std_opts.deep_clean
                    && !std_opts.shader_cache
                    && !std_opts.browser_cache
                    && !std_opts.app_cache
                    && !std_opts.thumbnails,
                "{p:?}"
            );
        }
    }
}
