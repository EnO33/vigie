//! Analyse des arguments : `vigie-shell [--ready-marker] [--ai-send PROVIDER] [URL]`.

use std::ffi::OsString;

use vigie_app::ai::ProviderKind;
use vigie_domain::{WebUrl, WebUrlError};

/// Arguments reconnus.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Args {
    pub(crate) ready_marker: bool,
    pub(crate) url: Option<WebUrl>,
    /// Diagnostic mode: one AI send from the command line, no window.
    pub(crate) ai_send: Option<ProviderKind>,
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
    #[error("--ai-send needs a provider: anthropic, openai, mistral or ollama")]
    MissingProvider,
    #[error("unknown provider: {0}")]
    UnknownProvider(String),
    /// The value is not echoed.
    #[error("unknown provider (value too long)")]
    ProviderTooLong,
    #[error("--ai-send is accepted only once")]
    TooManyAiSend,
}

/// Longest provider value echoed back in an error.
const MAX_ECHO_BYTES: usize = 32;

fn parse_provider(value: &str) -> Result<ProviderKind, ArgsError> {
    match value {
        "anthropic" => Ok(ProviderKind::Anthropic),
        "openai" => Ok(ProviderKind::OpenAi),
        "mistral" => Ok(ProviderKind::Mistral),
        "ollama" => Ok(ProviderKind::Ollama),
        _ if value.len() > MAX_ECHO_BYTES => Err(ArgsError::ProviderTooLong),
        _ => Err(ArgsError::UnknownProvider(value.to_owned())),
    }
}

/// Analyse les arguments (programme exclu).
pub(crate) fn parse_args(mut args: impl Iterator<Item = OsString>) -> Result<Args, ArgsError> {
    let mut ready_marker = false;
    let mut url = None;
    let mut ai_send = None;
    while let Some(arg) = args.next() {
        let arg = arg.into_string().map_err(|_| ArgsError::NotUnicode)?;
        if arg == "--ready-marker" {
            ready_marker = true;
        } else if arg == "--ai-send" {
            let value = args.next().ok_or(ArgsError::MissingProvider)?;
            let value = value.into_string().map_err(|_| ArgsError::NotUnicode)?;
            if ai_send.replace(parse_provider(&value)?).is_some() {
                return Err(ArgsError::TooManyAiSend);
            }
        } else if arg.starts_with('-') {
            return Err(ArgsError::UnknownFlag(arg));
        } else if url.replace(WebUrl::parse(&arg)?).is_some() {
            return Err(ArgsError::TooManyArguments);
        }
    }
    Ok(Args {
        ready_marker,
        url,
        ai_send,
    })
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
                url: WebUrl::parse("https://example.org").ok(),
                ai_send: None
            })
        );
    }

    #[test]
    fn no_arguments_is_blank() {
        assert_eq!(
            parse(&[]),
            Ok(Args {
                ready_marker: false,
                url: None,
                ai_send: None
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

    #[test]
    fn ai_send_providers() {
        for (name, kind) in [
            ("anthropic", ProviderKind::Anthropic),
            ("openai", ProviderKind::OpenAi),
            ("mistral", ProviderKind::Mistral),
            ("ollama", ProviderKind::Ollama),
        ] {
            assert_eq!(
                parse(&["--ai-send", name]).map(|a| a.ai_send),
                Ok(Some(kind))
            );
        }
    }

    #[test]
    fn ai_send_unknown_provider() {
        assert_eq!(
            parse(&["--ai-send", "gpt"]),
            Err(ArgsError::UnknownProvider("gpt".to_owned()))
        );
    }

    #[test]
    fn ai_send_long_provider_not_echoed() {
        let long = "x".repeat(33);
        let error = parse(&["--ai-send", &long]);
        assert_eq!(error, Err(ArgsError::ProviderTooLong));
        assert!(!format!("{error:?}").contains(&long));
    }

    #[test]
    fn ai_send_32_byte_provider_is_echoed() {
        let value = "x".repeat(32);
        assert_eq!(
            parse(&["--ai-send", &value]),
            Err(ArgsError::UnknownProvider(value))
        );
    }

    #[test]
    fn ai_send_twice() {
        assert_eq!(
            parse(&["--ai-send", "ollama", "--ai-send", "openai"]),
            Err(ArgsError::TooManyAiSend)
        );
    }

    #[test]
    fn ai_send_without_value() {
        assert_eq!(parse(&["--ai-send"]), Err(ArgsError::MissingProvider));
    }

    #[cfg(unix)]
    #[test]
    fn not_unicode() {
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![0xff, 0xfe]);
        assert_eq!(parse_args([bad].into_iter()), Err(ArgsError::NotUnicode));
    }
}
