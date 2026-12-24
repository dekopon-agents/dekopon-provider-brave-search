// SPDX-License-Identifier: MPL-2.0
//! The eleven commands: each struct is a command's flags, its capability's input and its schema.
//! Flag names and the fields they fill are adapted from Brave's `bx`.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use clap::builder::BoolishValueParser;
use clap::{Args, ValueEnum};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

/// What a refused value or combination should have been.
#[derive(Debug)]
pub struct Refused(pub Cow<'static, str>);

impl fmt::Display for Refused {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

macro_rules! texts {
    ($($name:ident($holds:expr, $expects:literal);)+) => {$(
        #[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
        #[serde(try_from = "String")]
        #[schemars(with = "String", description = $expects)]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = Refused;

            fn try_from(text: String) -> Result<Self, Refused> {
                let holds: fn(&str) -> bool = $holds;
                if holds(&text) { Ok(Self(text)) } else { Err(Refused($expects.into())) }
            }
        }

        impl FromStr for $name {
            type Err = Refused;

            fn from_str(text: &str) -> Result<Self, Refused> {
                text.to_owned().try_into()
            }
        }
    )+};
}

texts! {
    Query(
        |text| !text.trim().is_empty()
            && text.chars().count() <= 400
            && text.split_whitespace().count() <= 50,
        "1 to 400 characters and at most 50 words"
    );
    Line(
        |text| !text.is_empty() && text.len() <= 4096 && !text.contains(char::is_control),
        "one line of at most 4096 bytes"
    );
    Latitude(|text| degrees(text, 90.0), "decimal degrees from -90 to 90");
    Longitude(|text| degrees(text, 180.0), "decimal degrees from -180 to 180");
    Site(
        |text| !text.is_empty()
            && text.len() <= 253
            && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte)),
        "a domain such as example.com"
    );
    PlaceId(
        |text| !text.is_empty() && text.len() <= 256,
        "a place id printed by `bx places`"
    );
    Goggle(
        |text| text == PIPED_RULES
            || !text.is_empty()
                && text.len() <= 4096
                && !["@", "http://", "https://"].iter().any(|start| text.starts_with(start)),
        "inline rules of at most 4096 bytes, or @- to read them from a pipe; files and hosted rules are not supported"
    );
}

/// The `--goggles` value that stands for piped rules.
pub const PIPED_RULES: &str = "@-";
/// The `bx answers` question that stands for a piped JSON request.
pub const PIPED_REQUEST: &str = "-";

fn degrees(text: &str, limit: f64) -> bool {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    // `parse` alone would take "1e2", "inf" and "NaN".
    digits.starts_with(|first: char| first.is_ascii_digit())
        && digits.ends_with(|last: char| last.is_ascii_digit())
        && digits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
        && text
            .parse::<f64>()
            .is_ok_and(|degrees| degrees.abs() <= limit)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(try_from = "u32")]
pub struct Whole<const MIN: u32, const MAX: u32>(u32);

#[derive(Debug)]
pub struct OutOfRange {
    min: u32,
    max: u32,
}

impl fmt::Display for OutOfRange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "a whole number from {} to {}",
            self.min, self.max
        )
    }
}

impl std::error::Error for OutOfRange {}

impl<const MIN: u32, const MAX: u32> Whole<MIN, MAX> {
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl<const MIN: u32, const MAX: u32> TryFrom<u32> for Whole<MIN, MAX> {
    type Error = OutOfRange;

    fn try_from(number: u32) -> Result<Self, OutOfRange> {
        if (MIN..=MAX).contains(&number) {
            Ok(Self(number))
        } else {
            Err(OutOfRange { min: MIN, max: MAX })
        }
    }
}

impl<const MIN: u32, const MAX: u32> FromStr for Whole<MIN, MAX> {
    type Err = OutOfRange;

    fn from_str(text: &str) -> Result<Self, OutOfRange> {
        // Every way a number fails to parse has the same fix, so the range is the whole message.
        text.parse::<u32>()
            .map_or(Err(OutOfRange { min: MIN, max: MAX }), Self::try_from)
    }
}

impl<const MIN: u32, const MAX: u32> JsonSchema for Whole<MIN, MAX> {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        format!("Whole_{MIN}_{MAX}").into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "integer", "minimum": MIN, "maximum": MAX})
    }
}

macro_rules! choices {
    ($($name:ident { $($choice:ident),+ })+) => {$(
        #[derive(Clone, Copy, Debug, ValueEnum, Serialize, Deserialize, JsonSchema)]
        #[serde(rename_all = "kebab-case")]
        pub enum $name { $($choice),+ }
    )+};
}

choices! {
    SafeSearch { Off, Moderate, Strict }
    ImageSafeSearch { Off, Strict }
    Units { Metric, Imperial }
    Threshold { Strict, Balanced, Lenient, Disabled }
    Model { BravePro, Brave }
    ContextSize { Low, Medium, High }
    Section { Web, Discussions, Faq, Infobox, News, Videos, Query, Summarizer, Locations }
    Role { User, Assistant, System }
}

fn section(text: &str) -> Result<Section, Refused> {
    Section::from_str(text.trim(), false).map_err(|_unknown| {
        Refused(
            "one of web, discussions, faq, infobox, news, videos, query, summarizer, locations"
                .into(),
        )
    })
}

macro_rules! commands {
    ($(
        $(#[$about:meta])*
        $name:ident {
            own { $($(#[$own_meta:meta])* $own:ident: $own_type:ty,)* }
            flags { $($(#[$flag_meta:meta])* $flag:ident: $flag_type:ty,)* }
            switches { $($(#[$switch_meta:meta])* $switch:ident,)* }
        }
    )+) => {$(
        $(#[$about])*
        #[derive(Args, Serialize, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            $($(#[$own_meta])* pub $own: $own_type,)*
            $(
                $(#[$flag_meta])*
                #[arg(long)]
                #[serde(skip_serializing_if = "Option::is_none")]
                pub $flag: Option<$flag_type>,
            )*
            $(
                $(#[$switch_meta])*
                #[arg(long, num_args = 0..=1, default_missing_value = "true", value_parser = BoolishValueParser::new())]
                #[serde(skip_serializing_if = "Option::is_none")]
                pub $switch: Option<bool>,
            )*
            /// Print Brave's full JSON reply
            #[arg(long)]
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            pub json: bool,
        }
    )+};
}

commands! {
    /// Passages from web pages that answer a question; `bx "question"` runs this.
    ///
    /// Each page's text is cut at 600 characters; --json prints all of it.
    Context {
        own {
            /// The question, quoted
            #[arg(value_name = "QUESTION")]
            q: Query,
        }
        flags {
            /// How many pages, 10 if not given
            count: Whole<1, 50>,
            /// Market to search, such as US, or ALL
            country: Line,
            /// Language of the pages, such as en
            search_lang: Line,
            /// How much adult content to leave out
            safesearch: SafeSearch,
            /// pd, pw, pm or py for the last day, week, month or year, or 2026-01-01to2026-01-31
            freshness: Line,
            /// Most pages to take passages from
            #[arg(visible_alias = "max-urls")]
            maximum_number_of_urls: Whole<1, 50>,
            /// Rough size of all passages together; seen with --json
            #[arg(visible_alias = "max-tokens")]
            maximum_number_of_tokens: Whole<1024, 32768>,
            /// Most passages in all; seen with --json
            #[arg(visible_alias = "max-snippets")]
            maximum_number_of_snippets: Whole<1, 256>,
            /// Rough size of one page's passages; seen with --json
            #[arg(visible_alias = "max-tokens-per-url")]
            maximum_number_of_tokens_per_url: Whole<512, 8192>,
            /// Most passages from one page; seen with --json
            #[arg(visible_alias = "max-snippets-per-url")]
            maximum_number_of_snippets_per_url: Whole<1, 100>,
            /// How closely a passage must match
            #[arg(visible_alias = "threshold")]
            context_threshold_mode: Threshold,
            /// Inline ranking rules, up to three; \n ends a line and @- reads them from a pipe
            goggles: Vec<Goggle>,
            /// Only this site; repeatable
            include_site: Vec<Site>,
            /// Never this site; repeatable
            exclude_site: Vec<Site>,
            /// Latitude of the person asking
            #[arg(allow_hyphen_values = true)]
            lat: Latitude,
            /// Longitude of the person asking; needs --lat
            #[arg(allow_hyphen_values = true)]
            long: Longitude,
            /// Time zone of the person asking, such as Europe/Lisbon
            timezone: Line,
            /// City of the person asking
            city: Line,
            /// Region code of the person asking, such as CA
            state: Line,
            /// Region of the person asking, such as California
            state_name: Line,
            /// Country of the person asking, such as US
            loc_country: Line,
            /// Postal code of the person asking
            postal_code: Line,
        }
        switches {
            /// Whether Brave may correct the spelling first
            spellcheck,
            /// Add site names and icons; seen with --json
            enable_source_metadata,
            /// Include places near the person asking
            enable_local,
        }
    }

    /// Web pages
    Web {
        own {
            /// The search, quoted
            #[arg(value_name = "SEARCH")]
            q: Query,
        }
        flags {
            /// How many results, 10 if not given
            count: Whole<1, 20>,
            /// Page of results, from 0
            offset: Whole<0, 9>,
            /// Market to search, such as US, or ALL
            country: Line,
            /// Language of the pages, such as en
            search_lang: Line,
            /// Language of dates and labels, such as en-US
            ui_lang: Line,
            /// How much adult content to leave out
            safesearch: SafeSearch,
            /// pd, pw, pm or py for the last day, week, month or year, or 2026-01-01to2026-01-31
            freshness: Line,
            /// Kinds of result, comma-separated: web, discussions, faq, infobox, news, videos, query, summarizer, locations
            #[arg(value_delimiter = ',', value_parser = section)]
            result_filter: Vec<Section>,
            /// Units of distances and temperatures
            units: Units,
            /// Inline ranking rules, up to three; \n ends a line and @- reads them from a pipe
            goggles: Vec<Goggle>,
            /// Only this site; repeatable
            include_site: Vec<Site>,
            /// Never this site; repeatable
            exclude_site: Vec<Site>,
            /// Latitude of the person asking
            #[arg(allow_hyphen_values = true)]
            lat: Latitude,
            /// Longitude of the person asking; needs --lat
            #[arg(allow_hyphen_values = true)]
            long: Longitude,
            /// Time zone of the person asking, such as Europe/Lisbon
            timezone: Line,
            /// City of the person asking
            city: Line,
            /// Region code of the person asking, such as CA
            state: Line,
            /// Region of the person asking, such as California
            state_name: Line,
            /// Country of the person asking, such as US
            loc_country: Line,
            /// Postal code of the person asking
            postal_code: Line,
        }
        switches {
            /// Whether Brave marks matching words; seen with --json
            text_decorations,
            /// Whether Brave may correct the spelling first
            spellcheck,
            /// Up to five more excerpts from each page
            extra_snippets,
            /// Whether site:, "phrase" and -word in the search are operators
            operators,
        }
    }

    /// News articles
    News {
        own {
            /// The search, quoted
            #[arg(value_name = "SEARCH")]
            q: Query,
        }
        flags {
            /// How many results, 10 if not given
            count: Whole<1, 50>,
            /// Page of results, from 0
            offset: Whole<0, 9>,
            /// Market to search, such as US, or ALL
            country: Line,
            /// Language of the articles, such as en
            search_lang: Line,
            /// Language of dates and labels, such as en-US
            ui_lang: Line,
            /// How much adult content to leave out
            safesearch: SafeSearch,
            /// pd, pw, pm or py for the last day, week, month or year, or 2026-01-01to2026-01-31
            freshness: Line,
            /// Inline ranking rules, up to three; \n ends a line and @- reads them from a pipe
            goggles: Vec<Goggle>,
            /// Only this site; repeatable
            include_site: Vec<Site>,
            /// Never this site; repeatable
            exclude_site: Vec<Site>,
        }
        switches {
            /// Whether Brave may correct the spelling first
            spellcheck,
            /// Up to five more excerpts from each article
            extra_snippets,
            /// Whether site:, "phrase" and -word in the search are operators
            operators,
        }
    }

    /// Images, with the page each is on
    Images {
        own {
            /// The search, quoted
            #[arg(value_name = "SEARCH")]
            q: Query,
        }
        flags {
            /// How many results, 10 if not given
            count: Whole<1, 200>,
            /// Market to search, such as US, or ALL
            country: Line,
            /// Language of the pages, such as en
            search_lang: Line,
            /// Whether to leave out adult content
            safesearch: ImageSafeSearch,
        }
        switches {
            /// Whether Brave may correct the spelling first
            spellcheck,
        }
    }

    /// Videos, with length and channel
    Videos {
        own {
            /// The search, quoted
            #[arg(value_name = "SEARCH")]
            q: Query,
        }
        flags {
            /// How many results, 10 if not given
            count: Whole<1, 50>,
            /// Page of results, from 0
            offset: Whole<0, 9>,
            /// Market to search, such as US, or ALL
            country: Line,
            /// Language of the videos, such as en
            search_lang: Line,
            /// Language of dates and labels, such as en-US
            ui_lang: Line,
            /// How much adult content to leave out
            safesearch: SafeSearch,
            /// pd, pw, pm or py for the last day, week, month or year, or 2026-01-01to2026-01-31
            freshness: Line,
        }
        switches {
            /// Whether Brave may correct the spelling first
            spellcheck,
            /// Whether site:, "phrase" and -word in the search are operators
            operators,
        }
    }

    /// Shops, restaurants and other places near a location, with addresses
    Places {
        own {
            /// What to look for, quoted; leave out to list what is there
            #[arg(value_name = "SEARCH")]
            #[serde(skip_serializing_if = "Option::is_none")]
            q: Option<Query>,
        }
        flags {
            /// Where: "city state country" in the US, "city country" elsewhere
            location: Line,
            /// Where, instead of --location; needs --longitude
            #[arg(allow_hyphen_values = true)]
            latitude: Latitude,
            /// Needs --latitude
            #[arg(allow_hyphen_values = true)]
            longitude: Longitude,
            /// Prefer places within this many metres
            radius: Whole<0, 100_000>,
            /// How many results, 10 if not given
            count: Whole<1, 100>,
            /// Market to search, such as US
            country: Line,
            /// Language to search in, such as en
            search_lang: Line,
            /// Language of dates and labels, such as en-US
            ui_lang: Line,
            /// Units of distances and temperatures
            units: Units,
            /// How much adult content to leave out
            safesearch: SafeSearch,
        }
        switches {
            /// Whether Brave may correct the spelling first
            spellcheck,
        }
    }

    /// Look up places by the ids `bx places` prints; --json adds hours, phone and ratings.
    ///
    /// An id works for about eight hours.
    Pois {
        own {
            /// One to twenty ids
            #[arg(required = true, value_name = "ID")]
            ids: Vec<PlaceId>,
        }
        flags {
            /// Language to search in, such as en
            search_lang: Line,
            /// Language of dates and labels, such as en-US
            ui_lang: Line,
            /// Units of distances and temperatures
            units: Units,
            /// Latitude of the person asking, for distances
            #[arg(allow_hyphen_values = true)]
            lat: Latitude,
            /// Longitude of the person asking; needs --lat
            #[arg(allow_hyphen_values = true)]
            long: Longitude,
        }
        switches {}
    }

    /// AI-written descriptions of places, by the ids `bx places` prints.
    ///
    /// An id works for about eight hours.
    Descriptions {
        own {
            /// One to twenty ids
            #[arg(required = true, value_name = "ID")]
            ids: Vec<PlaceId>,
        }
        flags {}
        switches {}
    }

    /// Ways to finish a partly typed search
    Suggest {
        own {
            /// The start of a search, quoted
            #[arg(value_name = "SEARCH")]
            q: Query,
        }
        flags {
            /// How many suggestions, 10 if not given
            count: Whole<1, 20>,
            /// Language of the search, such as en
            lang: Line,
            /// Market to search, such as US
            country: Line,
        }
        switches {
            /// Add details, shown by --json; needs a paid Brave plan
            rich,
        }
    }

    /// The corrected spelling of a search
    Spellcheck {
        own {
            /// The search, quoted
            #[arg(value_name = "SEARCH")]
            q: Query,
        }
        flags {
            /// Language of the search, such as en
            lang: Line,
            /// Market to search, such as US
            country: Line,
        }
        switches {}
    }

    /// An AI-written answer to a question, with its sources when Brave sends them.
    ///
    /// `bx answers -` reads a JSON request from a pipe instead, such as
    /// {"messages":[{"role":"user","content":"why is the sky blue"}]}
    Answers {
        own {
            /// The question, quoted, or - for a piped JSON request
            #[arg(required = true, value_name = "QUESTION")]
            #[serde(skip_serializing_if = "Option::is_none")]
            q: Option<Query>,
            /// The conversation, instead of q
            #[arg(skip)]
            #[serde(skip_serializing_if = "Option::is_none")]
            messages: Option<Vec<Message>>,
            /// Answers always come whole, so this changes nothing
            #[arg(long = "no-stream", num_args = 0, default_missing_value = "false")]
            #[serde(skip_serializing_if = "Option::is_none")]
            stream: Option<bool>,
        }
        flags {
            /// Which Brave model answers
            model: Model,
            /// Market to search, such as US
            country: Line,
            /// Language of the answer, such as en
            language: Line,
            /// How much adult content to leave out
            safesearch: SafeSearch,
            /// Longest answer, in tokens
            max_completion_tokens: Whole<0, 100_000>,
            /// How much Brave reads before it answers
            search_context_size: ContextSize,
            /// City of the person asking
            user_city: Line,
            /// Country of the person asking, such as US
            user_country: Line,
            /// Region of the person asking, such as California
            user_region: Line,
            /// Time zone of the person asking, such as Europe/Lisbon
            user_timezone: Line,
        }
        switches {}
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Message {
    role: Role,
    content: String,
}
