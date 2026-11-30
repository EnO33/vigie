//! Analyse des arguments : `vigie-shell [--ready-marker] [URL]`.

use std::ffi::OsString;

use vigie_domain::{WebUrl, WebUrlError};

/// Arguments reconnus.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Args {
    pub(crate) ready_marker: bool,
    pub(crate) url: Option<WebUrl>,
}

/// Arguments refusés.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ArgsError {
    #[error(transparent)]
    InvalidUrl(#[from] WebUrlError),
    #[error("option inconnue : {0}")]
    UnknownFlag(String),
    #[error("une seule URL est acceptée")]
    TooManyArguments,
    #[error("argument non UTF-8")]
    NotUnicode,
}

/// Analyse les arguments (programme exclu).
pub(crate) fn parse_args(args: impl Iterator<Item = OsString>) -> Result<Args, ArgsError> {
    let mut ready_marker = false;
    let mut url = None;
    for arg in args {
        let arg = arg.into_string().map_err(|_| ArgsError::NotUnicode)?;
        if arg == "--ready-marker" {
            ready_marker = true;
        } else if arg.starts_with('-') {
            return Err(ArgsError::UnknownFlag(arg));
        } else if url.replace(WebUrl::parse(&arg)?).is_some() {
            return Err(ArgsError::TooManyArguments);
        }
    }
    Ok(Args { ready_marker, url })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, ArgsError> {
        parse_args(args.iter().map(OsString::from))
    }

    #[test]
    fn marker_and_url() {
        let args = parse(&["--ready-marker", "https://example.org"]);
        assert_eq!(
            args,
            Ok(Args {
                ready_marker: true,
                url: WebUrl::parse("https://example.org").ok()
            })
        );
    }

    #[test]
    fn no_arguments_is_blank() {
        assert_eq!(
            parse(&[]),
            Ok(Args {
                ready_marker: false,
                url: None
            })
        );
    }

    #[test]
    fn forbidden_scheme() {
        assert!(matches!(
            parse(&["ftp://x"]),
            Err(ArgsError::InvalidUrl(WebUrlError::ForbiddenScheme { .. }))
        ));
    }

    #[test]
    fn malformed_url() {
        assert!(matches!(
            parse(&["pas une url"]),
            Err(ArgsError::InvalidUrl(WebUrlError::Malformed(_)))
        ));
    }

    #[test]
    fn unknown_flag() {
        assert_eq!(
            parse(&["--x"]),
            Err(ArgsError::UnknownFlag("--x".to_owned()))
        );
    }

    #[test]
    fn two_urls() {
        assert_eq!(
            parse(&["https://a.test", "https://b.test"]),
            Err(ArgsError::TooManyArguments)
        );
    }

    #[cfg(unix)]
    #[test]
    fn not_unicode() {
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![0xff, 0xfe]);
        assert_eq!(parse_args([bad].into_iter()), Err(ArgsError::NotUnicode));
    }
}
