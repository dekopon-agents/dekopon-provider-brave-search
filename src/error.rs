// SPDX-License-Identifier: MPL-2.0
//! Why a command gave no results, one line each.

use std::fmt;

use dekopon_provider_sdk::provider::endpoint::InvalidBase;
use dekopon_provider_sdk::provider::{Code, Failure, HttpBuildError, HttpErrorCode, Response};
use serde_json::Value;

use crate::inputs::Refused;
use crate::rows;

/// Brave's burst limits last a second, so a longer wait is a spent quota.
const LONGEST_BURST: u64 = 60;

#[derive(Debug)]
pub enum Error {
    Refused(Refused),
    Stdin(std::io::Error),
    PipedRequest(serde_json::Error),
    Encode(serde_json::Error),
    Address(InvalidBase),
    Request(HttpBuildError),
    /// The code alone: the message may name hosts inside the operator's network.
    NoReply(HttpErrorCode),
    Key {
        status: u16,
    },
    Quota {
        status: u16,
        wait: Option<u64>,
    },
    RateLimit {
        wait: Option<u64>,
    },
    Rejected {
        status: u16,
        detail: Option<String>,
    },
    Reply(serde_json::Error),
    Output(std::io::Error),
}

impl Error {
    /// What a reply outside 200 to 299 means.
    pub fn from_reply(response: &Response) -> Self {
        // A body that isn't Brave's JSON leaves the status, which is printed either way.
        let body: Value = serde_json::from_slice(&response.body).unwrap_or_default();
        let status = response.status;
        match status {
            401 | 403 => Self::Key { status },
            402 => Self::Quota {
                status,
                wait: spent_window(response),
            },
            429 => match spent_window(response) {
                wait @ Some(LONGEST_BURST..) => Self::Quota { status, wait },
                wait => Self::RateLimit { wait },
            },
            // Brave's reference gives this code, not a 401, for a wrong key.
            _ if body.pointer("/error/code").and_then(Value::as_str)
                == Some("SUBSCRIPTION_TOKEN_INVALID") =>
            {
                Self::Key { status }
            }
            _ => Self::Rejected {
                status,
                detail: body
                    .pointer("/error/detail")
                    .and_then(Value::as_str)
                    .and_then(|detail| rows::cut(detail, 300)),
            },
        }
    }
}

/// Seconds until the used-up window resets. Brave lists its windows in one header, separated by
/// commas; a window whose limit is 0 doesn't apply to the plan, though it too has 0 remaining.
fn spent_window(response: &Response) -> Option<u64> {
    let windows = |name: &str| -> Vec<Option<u64>> {
        let header = response
            .headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case(name));
        let value = header.map_or(Default::default(), |header| {
            String::from_utf8_lossy(&header.value)
        });
        value
            .split(',')
            .map(|part| part.trim().parse().ok())
            .collect()
    };
    let limits = windows("X-RateLimit-Limit");
    let remaining = windows("X-RateLimit-Remaining");
    let resets = windows("X-RateLimit-Reset");
    remaining
        .into_iter()
        .zip(resets)
        .enumerate()
        .filter(|(index, (remaining, _))| {
            *remaining == Some(0) && limits.get(*index) != Some(&Some(0))
        })
        .filter_map(|(_, (_, reset))| reset)
        .max()
}

/// A wait in the largest unit that reads well, rounded up so that it is long enough.
struct Wait(u64);

impl fmt::Display for Wait {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (count, unit) = match self.0 {
            1 => return formatter.write_str("1 second"),
            seconds @ ..120 => (seconds, "seconds"),
            seconds @ ..7_200 => (seconds.div_ceil(60), "minutes"),
            seconds @ ..172_800 => (seconds.div_ceil(3_600), "hours"),
            seconds => (seconds.div_ceil(86_400), "days"),
        };
        write!(formatter, "{count} {unit}")
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refused) => refused.fmt(formatter),
            Self::Stdin(error) => write!(formatter, "could not read the piped text: {error}"),
            Self::PipedRequest(error) => {
                write!(formatter, "the piped JSON is not a request: {error}")
            }
            Self::Encode(error) => write!(formatter, "could not write the request: {error}"),
            Self::Address(error) => write!(formatter, "the baseUrl setting is wrong: {error}"),
            Self::Request(error) => write!(formatter, "could not build the request: {error}"),
            Self::NoReply(code) => write!(formatter, "no reply from Brave: {code}"),
            Self::Key { status } => write!(
                formatter,
                "Brave refused the API key for this command (HTTP {status}); the operator has to fix the key or its plan"
            ),
            Self::Quota { status, wait } => {
                write!(formatter, "the Brave quota is used up (HTTP {status}); ")?;
                match wait {
                    Some(seconds) => write!(formatter, "it resets in {}", Wait(*seconds)),
                    None => {
                        formatter.write_str("the operator has to add credit or raise its limit")
                    }
                }
            }
            Self::RateLimit { wait } => {
                formatter.write_str("too many Brave requests at once (HTTP 429); ")?;
                match wait {
                    Some(seconds) => write!(formatter, "wait {} and try again", Wait(*seconds)),
                    None => formatter.write_str("wait a little and try again"),
                }
            }
            Self::Rejected { status, detail } => {
                let what = if *status < 500 {
                    "refused the request"
                } else {
                    "had an error"
                };
                write!(formatter, "Brave {what} (HTTP {status})")?;
                detail
                    .as_ref()
                    .map_or(Ok(()), |detail| write!(formatter, ": {detail}"))
            }
            Self::Reply(error) => write!(formatter, "Brave's reply is not JSON: {error}"),
            Self::Output(error) => write!(formatter, "could not print the results: {error}"),
        }
    }
}

impl Failure for Error {
    fn code(&self) -> Code {
        match self {
            Self::Refused(_) | Self::Stdin(_) | Self::PipedRequest(_) => Code::USAGE,
            Self::Encode(_) | Self::Address(_) | Self::Request(_) => Code::new("invalid-request"),
            Self::NoReply(_) => Code::new("http-failed"),
            Self::Key { .. } => Code::new("unauthorized"),
            Self::Quota { .. } => Code::new("quota-used-up"),
            Self::RateLimit { .. } => Code::new("rate-limited"),
            Self::Rejected { .. } => Code::new("upstream-error"),
            Self::Reply(_) => Code::new("invalid-response"),
            Self::Output(_) => Code::new("output-failed"),
        }
    }
}
