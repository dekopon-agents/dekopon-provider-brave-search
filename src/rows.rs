// SPDX-License-Identifier: MPL-2.0
//! Short printed results. Brave documents nearly every field as optional, so a missing one is left
//! out of its row and never fails the reply. All of it is text from the web: every line of a row but
//! its title is indented, and no field can start a line of its own.

use serde_json::Value;

const SNIPPET: usize = 300;
const PASSAGES: usize = 600;

/// Reads one of Brave's results into a row, or nothing if it has nothing to show.
type Read = fn(&Value) -> Option<Row>;

pub struct Row {
    title: String,
    details: Vec<String>,
}

impl Row {
    fn new(
        title: Option<String>,
        details: impl IntoIterator<Item = Option<String>>,
    ) -> Option<Self> {
        let mut details: Vec<_> = details.into_iter().flatten().collect();
        let title = match title {
            Some(title) => title,
            None if details.is_empty() => return None,
            None => details.remove(0),
        };
        Some(Self { title, details })
    }
}

/// One result after another: its title, then its details, indented.
pub fn print(rows: &[Row]) -> String {
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.title);
        text.push('\n');
        for detail in &row.details {
            text.push_str("  ");
            text.push_str(detail);
            text.push('\n');
        }
    }
    text
}

pub fn each(reply: &Value, list: &str, row: Read) -> Vec<Row> {
    let results = reply.pointer(list).and_then(Value::as_array);
    results.into_iter().flatten().filter_map(row).collect()
}

pub fn page(result: &Value) -> Option<Row> {
    let more = result.pointer("/extra_snippets").and_then(Value::as_array);
    let more = more
        .into_iter()
        .flatten()
        .map(|excerpt| cut(excerpt.as_str()?, SNIPPET));
    Row::new(
        dated(text(result, "/title"), date(result)),
        [link(result, "/url"), text(result, "/description")]
            .into_iter()
            .chain(more),
    )
}

pub fn image(result: &Value) -> Option<Row> {
    let picture = link(result, "/properties/url").or_else(|| link(result, "/thumbnail/src"));
    Row::new(
        text(result, "/title"),
        [
            link(result, "/url"),
            picture.map(|url| format!("image: {url}")),
        ],
    )
}

pub fn video(result: &Value) -> Option<Row> {
    let channel = text(result, "/video/creator").or_else(|| text(result, "/video/publisher"));
    let about: Vec<_> = [text(result, "/video/duration"), channel]
        .into_iter()
        .flatten()
        .collect();
    Row::new(
        dated(text(result, "/title"), date(result)),
        [
            link(result, "/url"),
            (!about.is_empty()).then(|| about.join(", ")),
            text(result, "/description"),
        ],
    )
}

/// Places, and the cities and other areas Brave lists apart from them.
pub fn places(reply: &Value) -> Vec<Row> {
    let mut rows = each(reply, "/results", place);
    for areas in [
        "/cities",
        "/neighborhoods",
        "/regions",
        "/countries",
        "/addresses",
        "/streets",
    ] {
        rows.extend(each(reply, areas, |area| {
            Row::new(text(area, "/name"), [text(area, "/country")])
        }));
    }
    rows
}

fn place(result: &Value) -> Option<Row> {
    Row::new(
        text(result, "/title"),
        [
            text(result, "/postal_address/displayAddress"),
            link(result, "/url"),
            text(result, "/id").map(|id| format!("id: {id}")),
        ],
    )
}

pub fn description(result: &Value) -> Option<Row> {
    let words = result.pointer("/description")?.as_str()?;
    Row::new(text(result, "/id"), [cut(words, PASSAGES)])
}

pub fn phrase(result: &Value) -> Option<Row> {
    Row::new(text(result, "/query"), [])
}

/// Web results come first and fill the list. When the caller named the kinds it wants, every kind
/// gets its turn instead, so ten web pages can't crowd out the news it asked for.
pub fn web(reply: &Value, named: bool) -> Vec<Row> {
    let faq = |result: &Value| {
        Row::new(
            text(result, "/question"),
            [link(result, "/url"), text(result, "/answer")],
        )
    };
    let kinds: [(&str, Read); 7] = [
        ("/web/results", page),
        ("/discussions/results", page),
        ("/news/results", page),
        ("/videos/results", video),
        ("/faq/results", faq),
        ("/infobox/results", page),
        ("/locations/results", place),
    ];
    let lists = kinds.map(|(list, row)| each(reply, list, row));
    if !named {
        return lists.into_iter().flatten().collect();
    }
    let mut lists = lists.map(Vec::into_iter);
    let mut rows = Vec::new();
    loop {
        let before = rows.len();
        rows.extend(lists.iter_mut().filter_map(Iterator::next));
        if rows.len() == before {
            return rows;
        }
    }
}

pub fn passages(reply: &Value) -> Vec<Row> {
    let source = |found: &Value| {
        let url = found.pointer("/url").and_then(Value::as_str);
        let about = url.and_then(|url| reply.get("sources")?.get(url));
        // Four spellings of one date: in full, as 2026-01-31, as an age, and with the time.
        let date = about.and_then(|about| text(about, "/age/1").or_else(|| text(about, "/age/0")));
        let words = found.pointer("/snippets").and_then(Value::as_array);
        let words: Vec<_> = words
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        Row::new(
            dated(text(found, "/title").or_else(|| text(found, "/name")), date),
            [link(found, "/url"), cut(&words.join(" "), PASSAGES)],
        )
    };
    let grounding = reply.get("grounding");
    let list = |name| grounding.and_then(|found| found.get(name));
    let pages = list("generic").and_then(Value::as_array);
    let map = list("map").and_then(Value::as_array);
    list("poi")
        .into_iter()
        .chain(pages.into_iter().flatten())
        .chain(map.into_iter().flatten())
        .filter_map(source)
        .collect()
}

/// The answer whole, with its own line breaks, then its sources.
pub fn answer(reply: &Value) -> Vec<Row> {
    let Some(message) = reply.pointer("/choices/0/message") else {
        return Vec::new();
    };
    let words = message.get("content").and_then(Value::as_str);
    let words = words.map(|words| {
        let words = words.trim();
        words.replace(|letter: char| letter.is_control() && letter != '\n', " ")
    });
    let Some(title) = words.filter(|words| !words.is_empty()) else {
        return Vec::new();
    };
    let sources = each(message, "/citations", |source| {
        Row::new(link(source, "/url"), [])
    });
    let mut rows = vec![Row {
        title,
        details: Vec::new(),
    }];
    if !sources.is_empty() {
        rows.push(Row {
            title: "Sources:".to_owned(),
            details: sources
                .into_iter()
                .take(10)
                .map(|source| source.title)
                .collect(),
        });
    }
    rows
}

fn dated(title: Option<String>, date: Option<String>) -> Option<String> {
    match (title, date) {
        (Some(title), Some(date)) => Some(format!("{title} ({date})")),
        (title, _) => title,
    }
}

fn date(result: &Value) -> Option<String> {
    let day = text(result, "/page_age").and_then(|time| {
        let (day, _) = time.split_once('T')?;
        Some(day.to_owned())
    });
    day.or_else(|| text(result, "/age"))
        .or_else(|| text(result, "/page_age"))
}

fn text(value: &Value, path: &str) -> Option<String> {
    cut(value.pointer(path)?.as_str()?, SNIPPET)
}

/// An address whole: a shortened one wouldn't open.
fn link(value: &Value, path: &str) -> Option<String> {
    let url = value.pointer(path)?.as_str()?;
    let url: String = url
        .chars()
        .filter(|letter| !letter.is_whitespace() && !letter.is_control())
        .collect();
    (!url.is_empty()).then_some(url)
}

/// One line of readable text, without Brave's highlight tags, and shortened to `limit` characters.
pub fn cut(text: &str, limit: usize) -> Option<String> {
    let mut text = text.to_owned();
    for (code, letter) in [
        ("<strong>", ""),
        ("</strong>", ""),
        ("&quot;", "\""),
        ("&#x27;", "'"),
        ("&#39;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&nbsp;", " "),
        ("&amp;", "&"),
    ] {
        text = text.replace(code, letter);
    }
    let text = text.replace(char::is_control, " ");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(limit) {
        Some((end, _)) => Some(format!("{}…", text[..end].trim_end())),
        None => (!text.is_empty()).then_some(text),
    }
}
