//! LLM adapter: the shared HTTP policy, status mapping and bounded line reader that every
//! provider module builds on (ADR-0010 §1-§4). A `ureq::Error` is never formatted or logged:
//! it may hold the URL or headers, and the URL may carry a key.

pub mod http;
pub mod line_reader;

#[cfg(test)]
mod fake_server;
