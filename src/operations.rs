// SPDX-License-Identifier: MPL-2.0
//! What each command asks Brave and how its reply prints. Addresses and field names follow Brave's
//! `bx`.

use std::io::Read;
use std::ops::RangeInclusive;

use dekopon_provider_sdk::provider::endpoint::Base;
use dekopon_provider_sdk::provider::{self, Header, Request, method};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::Error;
use crate::inputs::{
    Answers, Context, Descriptions, Goggle, Images, News, PIPED_REQUEST, PIPED_RULES, Places, Pois,
    Refused, Site, Spellcheck, Suggest, Videos, Web,
};
use crate::rows::{self, Row};

const DEFAULT_COUNT: u32 = 10;
const MAX_PIPED_RULES: u64 = 4096;
const MAX_PIPED_REQUEST: u64 = 64 * 1024;

/// Whether an input breaks a rule, and the rule.
type Rule = (bool, &'static str);

pub trait Operation: Serialize + Sized {
    const METHOD: &'static str = method::GET;
    const PATH: &'static str;

    /// How many results to ask for, where Brave takes a count.
    fn count(&self) -> Option<u32> {
        None
    }

    /// The longest list to print.
    fn most_rows(&self) -> usize {
        self.count().unwrap_or(DEFAULT_COUNT) as usize
    }

    /// The rules between fields, which the types of the fields can't hold.
    fn rules(&self) -> Vec<Rule> {
        Vec::new()
    }

    fn check(&self) -> Result<(), Refused> {
        let broken: Vec<_> = self
            .rules()
            .into_iter()
            .filter_map(|(broken, rule)| broken.then_some(rule))
            .collect();
        if broken.is_empty() {
            return Ok(());
        }
        Err(Refused(broken.join("; ").into()))
    }

    fn reads_stdin(&self) -> bool {
        false
    }

    /// Replaces a marker for piped text with that text.
    fn with_stdin(self) -> Result<Self, Error> {
        Ok(self)
    }

    /// Moves fields to where Brave wants them, where that isn't the top level.
    fn arrange(_fields: &mut Map<String, Value>) {}

    fn json(&self) -> bool;

    fn rows(&self, reply: &Value) -> Vec<Row>;
}

macro_rules! operation {
    ($name:ident $path:literal { $($item:item)* }) => {
        impl Operation for $name {
            const PATH: &'static str = $path;

            fn json(&self) -> bool {
                self.json
            }

            $($item)*
        }
    };
}

macro_rules! counted {
    () => {
        fn count(&self) -> Option<u32> {
            Some(self.count.map_or(DEFAULT_COUNT, |count| count.get()))
        }
    };
}

macro_rules! goggles_from_stdin {
    () => {
        fn reads_stdin(&self) -> bool {
            self.goggles.iter().flatten().any(is_piped)
        }

        fn with_stdin(mut self) -> Result<Self, Error> {
            if self.reads_stdin() {
                let rules = Goggle::try_from(piped(MAX_PIPED_RULES)?).map_err(Error::Refused)?;
                if is_piped(&rules) {
                    return Err(Error::Refused(Refused(
                        "the piped rules are only @-".into(),
                    )));
                }
                for goggle in self.goggles.iter_mut().flatten() {
                    if is_piped(goggle) {
                        goggle.clone_from(&rules);
                    }
                }
            }
            Ok(self)
        }
    };
}

fn is_piped(goggle: &Goggle) -> bool {
    goggle.as_str() == PIPED_RULES
}

fn piped(limit: u64) -> Result<String, Error> {
    let stdin = provider::stdin().ok_or_else(|| Error::Refused(Refused(NOTHING_PIPED.into())))?;
    let mut text = String::new();
    stdin
        .take(limit + 1)
        .read_to_string(&mut text)
        .map_err(Error::Stdin)?;
    if text.len() as u64 > limit {
        return Err(Error::Refused(Refused("the piped text is too long".into())));
    }
    Ok(text)
}

pub const NOTHING_PIPED: &str = "nothing is piped in; put `cat FILE |` before bx";

operation!(Context "/res/v1/llm/context" {
    const METHOD: &'static str = method::POST;

    fn count(&self) -> Option<u32> {
        // Pages are picked from the counted results, so asking for more pages needs a larger count.
        let count = self.count.map(|count| count.get());
        let pages = self.maximum_number_of_urls.map(|pages| pages.get());
        Some(count.or(pages).unwrap_or(DEFAULT_COUNT))
    }

    fn rules(&self) -> Vec<Rule> {
        let mut rules = ranking(&self.goggles, &self.include_site, &self.exclude_site);
        rules.push((self.lat.is_none() && self.long.is_some(), LONG_ALONE));
        rules
    }

    goggles_from_stdin!();

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::passages(reply)
    }
});

operation!(Web "/res/v1/web/search" {
    counted!();

    fn rules(&self) -> Vec<Rule> {
        let mut rules = ranking(&self.goggles, &self.include_site, &self.exclude_site);
        rules.push((self.lat.is_none() && self.long.is_some(), LONG_ALONE));
        rules.push((
            self.result_filter.as_ref().is_some_and(Vec::is_empty),
            "name at least one kind in --result-filter",
        ));
        rules
    }

    goggles_from_stdin!();

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::web(reply, self.result_filter.is_some())
    }
});

operation!(News "/res/v1/news/search" {
    counted!();

    fn rules(&self) -> Vec<Rule> {
        ranking(&self.goggles, &self.include_site, &self.exclude_site)
    }

    goggles_from_stdin!();

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::each(reply, "/results", rows::page)
    }
});

operation!(Images "/res/v1/images/search" {
    counted!();

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::each(reply, "/results", rows::image)
    }
});

operation!(Videos "/res/v1/videos/search" {
    counted!();

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::each(reply, "/results", rows::video)
    }
});

operation!(Places "/res/v1/local/place_search" {
    counted!();

    fn rules(&self) -> Vec<Rule> {
        let coordinates = self.latitude.is_some() || self.longitude.is_some();
        vec![
            (
                self.latitude.is_some() != self.longitude.is_some(),
                "--latitude and --longitude go together",
            ),
            (
                self.location.is_some() && coordinates,
                "give --location or coordinates, not both",
            ),
            (
                self.q.is_none() && self.location.is_none() && !coordinates,
                "say what to look for or where, as in `bx places \"coffee\" --location \"lisbon portugal\"`",
            ),
        ]
    }

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::places(reply)
    }
});

operation!(Pois "/res/v1/local/pois" {
    fn most_rows(&self) -> usize {
        self.ids.len()
    }

    fn rules(&self) -> Vec<Rule> {
        vec![
            (!TWENTY.contains(&self.ids.len()), IDS),
            (self.lat.is_none() && self.long.is_some(), LONG_ALONE),
        ]
    }

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::places(reply)
    }
});

operation!(Descriptions "/res/v1/local/descriptions" {
    fn most_rows(&self) -> usize {
        self.ids.len()
    }

    fn rules(&self) -> Vec<Rule> {
        vec![(!TWENTY.contains(&self.ids.len()), IDS)]
    }

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::each(reply, "/results", rows::description)
    }
});

operation!(Suggest "/res/v1/suggest/search" {
    counted!();

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::each(reply, "/results", rows::phrase)
    }
});

operation!(Spellcheck "/res/v1/spellcheck/search" {
    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::each(reply, "/results", rows::phrase)
    }
});

operation!(Answers "/res/v1/chat/completions" {
    const METHOD: &'static str = method::POST;

    fn rules(&self) -> Vec<Rule> {
        let messages = self.messages.as_ref().map(Vec::len);
        vec![
            (self.stream == Some(true), "streaming is not supported"),
            (
                messages.is_some_and(|count| !(1..=32).contains(&count)),
                "messages holds 1 to 32 messages",
            ),
            (
                self.reads_stdin() && self.has_options(),
                "put the options in the piped JSON, not in flags",
            ),
            (
                self.q.is_some() == messages.is_some(),
                "give a question or messages, and not both",
            ),
        ]
    }

    fn reads_stdin(&self) -> bool {
        self.q.as_ref().is_some_and(|q| q.as_str() == PIPED_REQUEST)
    }

    fn with_stdin(self) -> Result<Self, Error> {
        if !self.reads_stdin() {
            return Ok(self);
        }
        let request: Self =
            serde_json::from_str(&piped(MAX_PIPED_REQUEST)?).map_err(Error::PipedRequest)?;
        if request.messages.is_none() {
            return Err(Error::Refused(Refused("the piped JSON needs messages, as in {\"messages\":[{\"role\":\"user\",\"content\":\"why is the sky blue\"}]}".into())));
        }
        Ok(Self { json: self.json || request.json, ..request })
    }

    fn arrange(fields: &mut Map<String, Value>) {
        if let Some(question) = fields.remove("q") {
            let message = json!([{"role": "user", "content": question}]);
            fields.insert("messages".to_owned(), message);
        }
        fields.insert("stream".to_owned(), false.into());
        let mut person = Map::new();
        for part in ["city", "country", "region", "timezone"] {
            if let Some(value) = fields.remove(&format!("user_{part}")) {
                person.insert(part.to_owned(), value);
            }
        }
        let mut options = Map::new();
        if let Some(size) = fields.remove("search_context_size") {
            options.insert("search_context_size".to_owned(), size);
        }
        if !person.is_empty() {
            let location = json!({"approximate": person});
            options.insert("user_location".to_owned(), location);
        }
        if !options.is_empty() {
            fields.insert("web_search_options".to_owned(), options.into());
        }
    }

    fn rows(&self, reply: &Value) -> Vec<Row> {
        rows::answer(reply)
    }
});

impl Answers {
    fn has_options(&self) -> bool {
        self.model.is_some()
            || self.country.is_some()
            || self.language.is_some()
            || self.safesearch.is_some()
            || self.max_completion_tokens.is_some()
            || self.search_context_size.is_some()
            || self.user_city.is_some()
            || self.user_country.is_some()
            || self.user_region.is_some()
            || self.user_timezone.is_some()
    }
}

const LONG_ALONE: &str = "--long needs --lat";
const IDS: &str = "give 1 to 20 ids";
const TWENTY: RangeInclusive<usize> = 1..=20;

fn ranking(
    goggles: &Option<Vec<Goggle>>,
    include: &Option<Vec<Site>>,
    exclude: &Option<Vec<Site>>,
) -> Vec<Rule> {
    let kinds = [goggles.is_some(), include.is_some(), exclude.is_some()];
    let mut sites = [include, exclude].into_iter().flatten().map(Vec::len);
    vec![
        (
            kinds.into_iter().filter(|given| *given).count() > 1,
            "give only one of --goggles, --include-site and --exclude-site",
        ),
        (
            goggles
                .as_ref()
                .is_some_and(|rules| !(1..=3).contains(&rules.len())),
            "give one to three --goggles",
        ),
        (
            sites.any(|sites| !TWENTY.contains(&sites)),
            "give 1 to 20 sites",
        ),
    ]
}

/// Where the person asking is goes in headers.
const PERSON: [(&str, &str); 8] = [
    ("lat", "X-Loc-Lat"),
    ("long", "X-Loc-Long"),
    ("timezone", "X-Loc-Timezone"),
    ("city", "X-Loc-City"),
    ("state", "X-Loc-State"),
    ("state_name", "X-Loc-State-Name"),
    ("loc_country", "X-Loc-Country"),
    ("postal_code", "X-Loc-Postal-Code"),
];

/// The request for a checked input. The broker adds the API key; nothing here sets it.
pub fn request<O: Operation>(input: &O, base: &Base) -> Result<Request, Error> {
    let mut fields = match serde_json::to_value(input).map_err(Error::Encode)? {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    fields.remove("json");
    if let Some(count) = input.count() {
        fields.insert("count".to_owned(), count.into());
    }
    if let Some(Value::Array(sections)) = fields.get("result_filter") {
        let joined = sections.iter().map(plain).collect::<Vec<_>>().join(",");
        fields.insert("result_filter".to_owned(), joined.into());
    }
    if let Some(rules) = ranking_rules(&mut fields) {
        fields.insert("goggles".to_owned(), rules.into());
    }
    O::arrange(&mut fields);

    let mut headers = Vec::new();
    for (field, header) in PERSON {
        if let Some(value) = fields.remove(field) {
            headers.push(Header::text(header, plain(&value)).map_err(Error::Request)?);
        }
    }
    let mut uri = base.join(O::PATH).map_err(Error::Address)?;
    let mut body = Vec::new();
    if O::METHOD == method::POST {
        headers.push(Header::text("Content-Type", "application/json").map_err(Error::Request)?);
        body = serde_json::to_vec(&fields).map_err(Error::Encode)?;
    } else {
        query(&mut uri, &fields);
    }
    let mut request = Request::new(O::METHOD, uri)
        .map_err(Error::Request)?
        .with_body(body);
    request.headers = headers;
    Ok(request)
}

/// Brave has no field for sites: ranking rules pick or drop them.
fn ranking_rules(fields: &mut Map<String, Value>) -> Option<Vec<String>> {
    let mut take = |name| match fields.remove(name)? {
        Value::Array(values) => Some(values.iter().map(plain).collect::<Vec<_>>()),
        _ => None,
    };
    let per_site = |rule: &str, sites: Vec<String>| {
        let lines: Vec<_> = sites.iter().map(|site| format!("{rule}{site}")).collect();
        lines.join("\n")
    };
    if let Some(sites) = take("include_site") {
        return Some(vec![format!(
            "$discard\n{}",
            per_site("$boost,site=", sites)
        )]);
    }
    if let Some(sites) = take("exclude_site") {
        return Some(vec![per_site("$discard,site=", sites)]);
    }
    let goggles = take("goggles")?;
    Some(
        goggles
            .iter()
            .map(|rules| rules.replace("\\n", "\n"))
            .collect(),
    )
}

fn plain(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

fn query(uri: &mut String, fields: &Map<String, Value>) {
    let mut separator = '?';
    for (name, value) in fields {
        let values = value
            .as_array()
            .map_or(std::slice::from_ref(value), Vec::as_slice);
        for value in values {
            uri.push(separator);
            uri.push_str(name);
            uri.push('=');
            for byte in plain(value).bytes() {
                if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                    uri.push(char::from(byte));
                } else {
                    uri.push_str(&format!("%{byte:02X}"));
                }
            }
            separator = '&';
        }
    }
}
