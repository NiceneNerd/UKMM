//! Classifies the first argument when no subcommand is present, such as a
//! `bcml:` one-click URL or a mod path from the OS.

use std::path::PathBuf;

#[derive(Debug)]
pub enum ArgAction {
    OneClick(String),
    ModPath(PathBuf),
    None,
}

pub fn classify_arg(arg: Option<String>) -> ArgAction {
    match arg {
        Some(arg) => {
            match arg.strip_prefix("bcml:") {
                Some(url) => ArgAction::OneClick(url.to_owned()),
                None => ArgAction::ModPath(arg.into()),
            }
        }
        None => ArgAction::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_bcml_url() {
        let url = "https://example.com/dl,mod,123";
        let action = classify_arg(Some(format!("bcml:{url}")));
        assert!(
            matches!(&action, ArgAction::OneClick(actual) if actual.as_str() == url),
            "expected OneClick({url:?}), got {action:?}"
        );
    }

    #[test]
    fn classifies_mod_path() {
        let path = "/tmp/mod.zip";
        let action = classify_arg(Some(path.into()));
        assert!(
            matches!(&action, ArgAction::ModPath(actual) if actual.as_path() == std::path::Path::new(path)),
            "expected ModPath({path:?}), got {action:?}"
        );
    }

    #[test]
    fn missing_arg_is_none() {
        assert!(matches!(classify_arg(None), ArgAction::None));
    }
}
