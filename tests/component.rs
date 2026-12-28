// SPDX-License-Identifier: MPL-2.0
//! The built component on the broker's own host, against a local HTTPS server.
//!
//! Every reply here is made up from the shapes Brave documents; none was recorded from Brave.

use std::path::PathBuf;

use dekopon_brave_search_provider::Brave;
use dekopon_provider_sdk::provider::{self, Header, Request, Response};
use dekopon_provider_sdk::{CommandRunOutcome, provider::manifest};
use dekopon_provider_sdk_testkit::{ComponentOutput, Harness, HttpScript, Native, conformance};
use serde_json::{Value, json};

type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn component() -> Outcome<PathBuf> {
    let path = std::env::var_os("DEKOPON_PROVIDER_COMPONENT")
        .ok_or("run ./build.sh and set DEKOPON_PROVIDER_COMPONENT")?;
    Ok(path.into())
}

fn command(args: &[&str]) -> CommandRunOutcome {
    let argv: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
    provider::command::<Brave>(&argv, true)
}

fn proposed(args: &[&str]) -> Outcome<(String, Value)> {
    match command(args) {
        CommandRunOutcome::Proposed {
            capability, input, ..
        } => Ok((capability.to_string(), input)),
        other => Err(format!("{args:?} proposed nothing: {other:?}").into()),
    }
}

fn reply(status: u16, headers: &[(&str, &str)], body: &Value) -> Response {
    let headers = headers.iter().map(|(name, value)| Header {
        name: (*name).to_owned(),
        value: value.as_bytes().to_vec(),
    });
    Response {
        status,
        headers: headers.collect(),
        body: body.to_string().into_bytes(),
    }
}

/// Runs `bx` with these arguments against a server that gives this reply.
fn bx_piped(args: &[&str], piped: Option<&str>, response: Response) -> Outcome<ComponentOutput> {
    let (capability, input) = proposed(args)?;
    let method = match capability.as_str() {
        "bx.context" | "bx.answers" => "POST",
        _ => "GET",
    };
    let mut run =
        Harness::<Brave>::get(component()?).http(HttpScript::new("localhost", method, response));
    if let Some(piped) = piped {
        run = run.stdin(piped);
    }
    let base = run.origin().ok_or("missing test server origin")?.to_owned();
    Ok(run
        .settings(json!({ "baseUrl": base }))
        .call(&capability, input)?)
}

fn bx(args: &[&str], response: Response) -> Outcome<ComponentOutput> {
    bx_piped(args, None, response)
}

fn printed(output: &ComponentOutput) -> Outcome<&str> {
    assert_eq!(output.status, 0, "{}", output.stderr);
    Ok(std::str::from_utf8(&output.stdout)?)
}

fn sent(output: ComponentOutput) -> Outcome<Request> {
    output
        .http_request
        .ok_or_else(|| "the component sent no request".into())
}

/// The path and query, without the local server's address.
fn target(request: &Request) -> Outcome<&str> {
    let after_scheme = request
        .uri
        .strip_prefix("https://")
        .ok_or("expected an HTTPS request")?;
    let path = after_scheme.find('/').ok_or("missing request path")?;
    Ok(&after_scheme[path..])
}

fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    let header = request
        .headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case(name))?;
    std::str::from_utf8(&header.value).ok()
}

struct Case {
    args: &'static [&'static str],
    target: &'static str,
    /// The JSON body of a POST.
    body: Option<Value>,
    reply: Value,
    prints: &'static str,
    empty: Value,
}

fn cases() -> Vec<Case> {
    let place = json!({
        "title": "Harbour Coffee",
        "url": "https://coffee.example/harbour",
        "postal_address": {"displayAddress": "1 Quay Street, Lisbon"},
        "contact": {"telephone": "+351 000"},
        "id": "loc-1="
    });
    vec![
        Case {
            args: &["why is the sky blue"],
            target: "/res/v1/llm/context",
            body: Some(json!({"q": "why is the sky blue", "count": 10})),
            reply: json!({
                "grounding": {
                    "generic": [{
                        "url": "https://sky.example/blue",
                        "title": "Why the sky is blue",
                        "snippets": ["Air scatters blue light.", "Red light passes."]
                    }],
                    "poi": null,
                    "map": [{"name": "Sky Museum", "url": "https://museum.example/", "snippets": ["Open daily."]}]
                },
                "sources": {"https://sky.example/blue": {
                    "title": "Why the sky is blue",
                    "age": ["Monday, December 14, 2026", "2026-12-14", "10 days ago", "2026-12-14T08:00:00"]
                }}
            }),
            prints: "Why the sky is blue (2026-12-14)\n  https://sky.example/blue\n  Air scatters blue light. Red light passes.\nSky Museum\n  https://museum.example/\n  Open daily.\n",
            empty: json!({"grounding": {"generic": [], "map": []}, "sources": {}}),
        },
        Case {
            args: &["web", "tide tables"],
            target: "/res/v1/web/search?count=10&q=tide%20tables",
            body: None,
            reply: json!({"type": "search", "web": {"results": [
                {"title": "Tide tables", "url": "https://tides.example/?a=1&b=2", "page_age": "2026-11-30T06:00:00", "age": "3 weeks ago", "description": "High <strong>tide</strong> &amp; low tide."},
                {"title": "Undated", "url": "https://undated.example/"}
            ]}}),
            prints: "Tide tables (2026-11-30)\n  https://tides.example/?a=1&b=2\n  High tide & low tide.\nUndated\n  https://undated.example/\n",
            empty: json!({"type": "search", "query": {"original": "tide tables"}}),
        },
        Case {
            args: &["news", "bridge repairs", "--freshness", "pw"],
            target: "/res/v1/news/search?count=10&freshness=pw&q=bridge%20repairs",
            body: None,
            reply: json!({"type": "news", "results": [
                {"title": "Bridge shut", "url": "https://news.example/bridge", "age": "2 hours ago", "description": "Repairs begin."}
            ]}),
            prints: "Bridge shut (2 hours ago)\n  https://news.example/bridge\n  Repairs begin.\n",
            empty: json!({"type": "news", "results": []}),
        },
        Case {
            args: &["images", "red kite"],
            target: "/res/v1/images/search?count=10&q=red%20kite",
            body: None,
            reply: json!({"type": "images", "results": [
                {"title": "Red kite", "url": "https://birds.example/kite", "thumbnail": {"src": "https://img.example/t"}, "properties": {"url": "https://birds.example/kite.jpg"}}
            ]}),
            prints: "Red kite\n  https://birds.example/kite\n  image: https://birds.example/kite.jpg\n",
            empty: json!({"type": "images", "results": []}),
        },
        Case {
            args: &["videos", "tie a bowline"],
            target: "/res/v1/videos/search?count=10&q=tie%20a%20bowline",
            body: None,
            reply: json!({"type": "videos", "results": [
                {"title": "Bowline", "url": "https://video.example/1", "page_age": "2025-05-01T00:00:00", "description": "A knot.", "video": {"duration": "03:15", "creator": "Knots Daily"}}
            ]}),
            prints: "Bowline (2025-05-01)\n  https://video.example/1\n  03:15, Knots Daily\n  A knot.\n",
            empty: json!({"type": "videos", "results": null}),
        },
        Case {
            args: &["places", "coffee", "--location", "lisbon portugal"],
            target: "/res/v1/local/place_search?count=10&location=lisbon%20portugal&q=coffee",
            body: None,
            reply: json!({"type": "locations", "results": [place], "cities": [{"name": "Lisbon", "country": "Portugal"}]}),
            prints: "Harbour Coffee\n  1 Quay Street, Lisbon\n  https://coffee.example/harbour\n  id: loc-1=\nLisbon\n  Portugal\n",
            empty: json!({"type": "locations", "results": [], "cities": []}),
        },
        Case {
            args: &["pois", "loc-1=", "loc 2"],
            target: "/res/v1/local/pois?ids=loc-1%3D&ids=loc%202",
            body: None,
            reply: json!({"type": "local_pois", "results": [place]}),
            prints: "Harbour Coffee\n  1 Quay Street, Lisbon\n  https://coffee.example/harbour\n  id: loc-1=\n",
            empty: json!({"type": "local_pois", "results": []}),
        },
        Case {
            args: &["descriptions", "loc-1="],
            target: "/res/v1/local/descriptions?ids=loc-1%3D",
            body: None,
            reply: json!({"type": "local_descriptions", "results": [{"id": "loc-1=", "description": "A small\ncafé."}]}),
            prints: "loc-1=\n  A small café.\n",
            empty: json!({"type": "local_descriptions", "results": [{"id": "loc-1=", "description": null}]}),
        },
        Case {
            args: &["suggest", "how to t"],
            target: "/res/v1/suggest/search?count=10&q=how%20to%20t",
            body: None,
            reply: json!({"type": "suggest", "results": [{"query": "how to tie a tie", "type": "query"}, {"query": "how to tile", "title": "Tiling"}]}),
            prints: "how to tie a tie\nhow to tile\n",
            empty: json!({"type": "suggest", "results": []}),
        },
        Case {
            args: &["spellcheck", "acomodation"],
            target: "/res/v1/spellcheck/search?q=acomodation",
            body: None,
            reply: json!({"type": "spellcheck", "query": {"original": "acomodation"}, "results": [{"query": "accommodation"}]}),
            prints: "accommodation\n",
            empty: json!({"type": "spellcheck", "query": {"original": "x"}, "results": []}),
        },
        Case {
            args: &[
                "answers",
                "how high is everest",
                "--user-city",
                "Oslo",
                "--search-context-size",
                "low",
            ],
            target: "/res/v1/chat/completions",
            body: Some(json!({
                "messages": [{"role": "user", "content": "how high is everest"}],
                "stream": false,
                "web_search_options": {"search_context_size": "low", "user_location": {"approximate": {"city": "Oslo"}}}
            })),
            reply: json!({"object": "chat.completion", "choices": [{"message": {
                "role": "assistant",
                "content": "8,849 metres.\n\n- Measured in 2020",
                "citations": [{"url": "https://peaks.example/everest"}]
            }}]}),
            prints: "8,849 metres.\n\n- Measured in 2020\nSources:\n  https://peaks.example/everest\n",
            empty: json!({"choices": []}),
        },
    ]
}

#[test]
fn the_component_is_the_one_declared_here() -> Outcome {
    conformance::<Brave>(component()?)?;
    let manifest = manifest::<Brave>()?;
    let capabilities: Vec<_> = manifest
        .capabilities
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(
        capabilities,
        [
            "bx.context",
            "bx.web",
            "bx.news",
            "bx.images",
            "bx.videos",
            "bx.places",
            "bx.pois",
            "bx.descriptions",
            "bx.suggest",
            "bx.spellcheck",
            "bx.answers"
        ]
    );
    Ok(())
}

#[test]
fn each_command_sends_its_request_and_prints_rows() -> Outcome {
    let cases = cases();
    assert_eq!(cases.len(), 11);
    for case in cases {
        let output = bx(case.args, reply(200, &[], &case.reply))?;
        assert_eq!(printed(&output)?, case.prints, "{:?}", case.args);
        let request = sent(output)?;
        assert_eq!(target(&request)?, case.target);
        match case.body {
            Some(body) => {
                assert_eq!(request.method, "POST");
                assert_eq!(header(&request, "content-type"), Some("application/json"));
                assert_eq!(serde_json::from_slice::<Value>(&request.body)?, body);
            }
            None => {
                assert_eq!(request.method, "GET");
                assert!(request.body.is_empty());
            }
        }
        // The broker adds the key, and this server has none to add.
        assert_eq!(header(&request, "x-subscription-token"), None);
        assert_eq!(header(&request, "authorization"), None);
    }
    Ok(())
}

#[test]
fn no_results_is_one_line_and_a_success() -> Outcome {
    for case in cases() {
        let output = bx(case.args, reply(200, &[], &case.empty))?;
        assert_eq!(printed(&output)?, "No results.\n", "{:?}", case.args);
    }
    Ok(())
}

#[test]
fn json_prints_the_whole_reply_and_never_reaches_brave() -> Outcome {
    let body = json!({"web": {"results": []}, "new_field": [1.50, "é"]});
    let output = bx(&["web", "x", "--json"], reply(200, &[], &body))?;
    assert_eq!(printed(&output)?, format!("{body}\n"));
    assert_eq!(target(&sent(output)?)?, "/res/v1/web/search?count=10&q=x");

    let output = bx(&["x", "--json"], reply(200, &[], &body))?;
    assert_eq!(printed(&output)?, format!("{body}\n"));
    let sent: Value = serde_json::from_slice(&sent(output)?.body)?;
    assert_eq!(sent, json!({"q": "x", "count": 10}));
    Ok(())
}

#[test]
fn ten_results_print_unless_a_count_is_given() -> Outcome {
    let results: Vec<_> = (1..=20)
        .map(|n| json!({"title": format!("r{n}"), "url": "https://a.example/"}))
        .collect();
    let body = json!({"web": {"results": results}});
    let output = bx(&["web", "x"], reply(200, &[], &body))?;
    assert_eq!(printed(&output)?.matches("https://").count(), 10);
    let output = bx(&["web", "x", "--count", "12"], reply(200, &[], &body))?;
    assert_eq!(printed(&output)?.matches("https://").count(), 12);
    assert_eq!(target(&sent(output)?)?, "/res/v1/web/search?count=12&q=x");
    // Asking for more pages asks for the results they are picked from.
    let output = bx(&["x", "--max-urls", "15"], reply(200, &[], &json!({})))?;
    let body: Value = serde_json::from_slice(&sent(output)?.body)?;
    assert_eq!(body["count"], 15);
    Ok(())
}

#[test]
fn every_kind_of_web_result_asked_for_gets_its_turn() -> Outcome {
    let row = |title: &str| json!({"title": title, "url": "https://a.example/"});
    let body = json!({
        "web": {"results": [row("w1"), row("w2"), row("w3")]},
        "news": {"results": [row("n1")]},
        "faq": {"results": [{"question": "q1", "answer": "Because.", "title": "t", "url": "https://b.example/"}]}
    });
    let titles = |text: &str| -> Vec<String> {
        let titles = text.lines().filter(|line| !line.starts_with(' '));
        titles.map(str::to_owned).collect()
    };
    let filtered = [
        "web",
        "x",
        "--count",
        "4",
        "--result-filter",
        "web, news,faq",
    ];
    let output = bx(&filtered, reply(200, &[], &body))?;
    assert_eq!(titles(printed(&output)?), ["w1", "n1", "q1", "w2"]);
    let request = sent(output)?;
    assert!(target(&request)?.ends_with("&result_filter=web%2Cnews%2Cfaq"));
    let output = bx(&["web", "x", "--count", "4"], reply(200, &[], &body))?;
    assert_eq!(titles(printed(&output)?), ["w1", "w2", "w3", "n1"]);
    Ok(())
}

#[test]
fn text_from_the_web_stays_in_its_row_and_is_cut() -> Outcome {
    let body = json!({"results": [
        {"title": "One\nTwo\u{1b}[31m", "url": "https://a.example/\nThree", "description": "é".repeat(400)},
        {"title": null, "url": "https://untitled.example/"},
        {"title": "", "url": ""},
        7
    ]});
    let output = bx(&["news", "x"], reply(200, &[], &body))?;
    let expected = format!(
        "One Two [31m\n  https://a.example/Three\n  {}…\nhttps://untitled.example/\n",
        "é".repeat(300)
    );
    assert_eq!(printed(&output)?, expected);
    Ok(())
}

#[test]
fn sites_rules_and_the_person_asking_go_where_brave_wants_them() -> Outcome {
    let none = || reply(200, &[], &json!({}));
    let output = bx(
        &[
            "web",
            "x",
            "--include-site",
            "a.example",
            "--include-site",
            "b.example",
            "--lat",
            "-1.5",
            "--long",
            "2",
            "--city",
            "São Paulo",
            "--spellcheck",
            "false",
        ],
        none(),
    )?;
    let request = sent(output)?;
    assert_eq!(
        target(&request)?,
        "/res/v1/web/search?count=10&goggles=%24discard%0A%24boost%2Csite%3Da.example%0A%24boost%2Csite%3Db.example&q=x&spellcheck=false"
    );
    assert_eq!(header(&request, "x-loc-lat"), Some("-1.5"));
    assert_eq!(header(&request, "x-loc-long"), Some("2"));
    assert_eq!(header(&request, "x-loc-city"), Some("São Paulo"));

    let output = bx(&["x", "--exclude-site", "a.example"], none())?;
    let body: Value = serde_json::from_slice(&sent(output)?.body)?;
    assert_eq!(body["goggles"], json!(["$discard,site=a.example"]));

    let rules = [
        "news",
        "x",
        "--goggles",
        "$boost,site=a.example\\n$discard",
        "--goggles",
        "@-",
    ];
    let output = bx_piped(&rules, Some("$downrank,site=b.example"), none())?;
    assert_eq!(
        target(&sent(output)?)?,
        "/res/v1/news/search?count=10&goggles=%24boost%2Csite%3Da.example%0A%24discard&goggles=%24downrank%2Csite%3Db.example&q=x"
    );
    Ok(())
}

#[test]
fn a_piped_request_is_sent_and_a_bad_one_is_not() -> Outcome {
    let messages =
        r#"{"messages":[{"role":"user","content":"hi"}],"model":"brave","stream":false}"#;
    let answer = json!({"choices": [{"message": {"content": "Hello."}}]});
    let output = bx_piped(
        &["answers", "-", "--no-stream"],
        Some(messages),
        reply(200, &[], &answer),
    )?;
    assert_eq!(printed(&output)?, "Hello.\n");
    let body: Value = serde_json::from_slice(&sent(output)?.body)?;
    assert_eq!(body, serde_json::from_str::<Value>(messages)?);

    let long = format!(
        r#"{{"messages":[{{"role":"user","content":"{}"}}]}}"#,
        "x".repeat(65_536)
    );
    for (piped, says) in [
        ("", "the piped JSON is not a request"),
        ("[]", "the piped JSON is not a request"),
        (r#"{"q":"hi"}"#, "the piped JSON needs messages"),
        (r#"{"messages":[]}"#, "1 to 32 messages"),
        (
            r#"{"messages":[{"role":"user","content":"x"}],"stream":true}"#,
            "streaming",
        ),
        (
            r#"{"messages":[{"role":"user","content":"x","url":"/admin"}]}"#,
            "unknown field `url`",
        ),
        (&long, "too long"),
    ] {
        let run = Harness::<Brave>::get(component()?)
            .stdin(piped)
            .call("bx.answers", json!({"q": "-"}))?;
        assert_refused(&run, 2, says);
    }
    Ok(())
}

fn assert_refused(run: &ComponentOutput, status: u8, says: &str) {
    assert_eq!(run.status, status, "{}", run.stderr);
    assert!(
        run.stderr.contains(says),
        "{says:?} is not in {:?}",
        run.stderr
    );
    assert_eq!(run.stderr.lines().count(), 1, "{}", run.stderr);
    assert!(run.stdout.is_empty());
    assert!(run.http_calls.is_empty());
}

#[test]
fn a_wrong_input_or_setting_is_refused_before_any_request() -> Outcome {
    for (capability, input) in [
        ("bx.web", json!({"q": "x", "endpoint": "/admin"})),
        ("bx.web", json!({"q": "x", "count": 21})),
        ("bx.web", json!({"q": "x", "offset": 10})),
        ("bx.web", json!({"q": "a".repeat(401)})),
        ("bx.web", json!({"q": "word ".repeat(51)})),
        ("bx.web", json!({"q": "x", "lat": "1\r\nAuthorization: x"})),
        ("bx.web", json!({"q": "x", "lat": "1e2"})),
        ("bx.web", json!({"q": "x", "long": "4"})),
        (
            "bx.web",
            json!({"q": "x", "include_site": ["a.example/../"]}),
        ),
        (
            "bx.web",
            json!({"q": "x", "goggles": ["https://rules.example"]}),
        ),
        ("bx.web", json!({"q": "x", "goggles": ["a", "b", "c", "d"]})),
        (
            "bx.web",
            json!({"q": "x", "goggles": ["a"], "include_site": ["a.example"]}),
        ),
        ("bx.web", json!({"q": "x", "goggles": []})),
        ("bx.web", json!({"q": "x", "include_site": []})),
        (
            "bx.web",
            json!({"q": "x", "exclude_site": vec!["a.example"; 21]}),
        ),
        ("bx.web", json!({"q": "x", "result_filter": []})),
        ("bx.web", json!({"q": "x", "goggles": ["@-"]})),
        ("bx.context", json!({"count": 5})),
        ("bx.images", json!({"q": "x", "safesearch": "moderate"})),
        ("bx.places", json!({})),
        ("bx.places", json!({"q": "x", "latitude": "1"})),
        (
            "bx.places",
            json!({"location": "oslo", "latitude": "1", "longitude": "1"}),
        ),
        (
            "bx.places",
            json!({"q": "x", "latitude": "1", "longitude": "181"}),
        ),
        ("bx.pois", json!({"ids": []})),
        ("bx.descriptions", json!({"ids": vec!["a"; 21]})),
        ("bx.answers", json!({})),
        ("bx.answers", json!({"q": "x", "stream": true})),
        (
            "bx.answers",
            json!({"q": "x", "messages": [{"role": "user", "content": "y"}]}),
        ),
        (
            "bx.answers",
            json!({"messages": [{"role": "tool", "content": "y"}]}),
        ),
    ] {
        let run = Harness::<Brave>::get(component()?).call(capability, input)?;
        assert_refused(&run, 2, "");
    }
    // Every broken rule is named at once.
    let input = json!({"q": "x", "long": "4", "goggles": ["a"], "exclude_site": ["a.example"]});
    let run = Harness::<Brave>::get(component()?).call("bx.web", input)?;
    assert_refused(
        &run,
        2,
        "give only one of --goggles, --include-site and --exclude-site; --long needs --lat",
    );
    for settings in [
        json!({"baseUrl": "https://user@brave.example"}),
        json!({"baseUrl": "ftp://brave.example"}),
        json!({"apiKey": "x"}),
    ] {
        let run = Harness::<Brave>::get(component()?)
            .settings(settings)
            .call("bx.web", json!({"q": "x"}))?;
        assert_refused(&run, 1, "settings");
    }
    Ok(())
}

#[test]
fn each_refusal_from_brave_has_its_own_line() -> Outcome {
    let error = |code: &str, detail: &str| json!({"type": "ErrorResponse", "error": {"code": code, "detail": detail}});
    let month = 1_419_704;
    let key = "Brave refused the API key for this command (HTTP 4XX); the operator has to fix the key or its plan\n";
    let headers = |limit, remaining, reset| {
        vec![
            ("X-RateLimit-Limit", limit),
            ("X-RateLimit-Remaining", remaining),
            ("X-RateLimit-Reset", reset),
        ]
    };
    let both = format!("1, {month}");
    for (status, headers, body, line) in [
        (401, vec![], error("X", "x"), key.replace("4XX", "401")),
        (403, vec![], json!("not Brave's JSON"), key.replace("4XX", "403")),
        (
            422,
            vec![],
            error("SUBSCRIPTION_TOKEN_INVALID", "The provided API key is invalid."),
            key.replace("4XX", "422"),
        ),
        (
            422,
            vec![],
            error("VALIDATION", "Unable to validate\nrequest parameter(s)"),
            "Brave refused the request (HTTP 422): Unable to validate request parameter(s)\n".to_owned(),
        ),
        (
            402,
            vec![],
            error("CREDIT_EXHAUSTED", "x"),
            "the Brave quota is used up (HTTP 402); the operator has to add credit or raise its limit\n".to_owned(),
        ),
        (
            402,
            headers("50, 2000", "49, 0", &both),
            error("USAGE_LIMIT_EXCEEDED", "x"),
            "the Brave quota is used up (HTTP 402); it resets in 17 days\n".to_owned(),
        ),
        // A spent second, with some of the month left.
        (
            429,
            headers("1, 2000", "0, 1500", &both),
            error("RATE_LIMITED", "x"),
            "too many Brave requests at once (HTTP 429); wait 1 second and try again\n".to_owned(),
        ),
        // A spent month, with this second free.
        (
            429,
            headers("1, 2000", "1, 0", &both),
            error("QUOTA_LIMITED", "x"),
            "the Brave quota is used up (HTTP 429); it resets in 17 days\n".to_owned(),
        ),
        // A plan without a monthly quota always has 0 of its 0 remaining.
        (
            429,
            headers("50, 0", "0, 0", &both),
            error("RATE_LIMITED", "x"),
            "too many Brave requests at once (HTTP 429); wait 1 second and try again\n".to_owned(),
        ),
        (
            429,
            vec![],
            json!({}),
            "too many Brave requests at once (HTTP 429); wait a little and try again\n".to_owned(),
        ),
        (503, vec![], json!([]), "Brave had an error (HTTP 503)\n".to_owned()),
    ] {
        let output = bx(&["web", "x"], reply(status, &headers, &body))?;
        assert_eq!(output.stderr, line);
        assert_eq!(output.status, 1);
        assert!(output.stdout.is_empty());
    }
    Ok(())
}

#[test]
fn an_unusable_reply_says_why() -> Outcome {
    let html = Response {
        status: 200,
        headers: Vec::new(),
        body: b"<html>".to_vec(),
    };
    let output = bx(&["web", "x"], html)?;
    assert_eq!(output.status, 1);
    assert!(
        output.stderr.starts_with("Brave's reply is not JSON: "),
        "{}",
        output.stderr
    );

    // Without a scripted server the call fails with a code and a message; only the code prints.
    let output = Native::<Brave>::new().call("bx.web", r#"{"q":"x"}"#);
    assert_eq!(output.status, 1);
    assert_eq!(output.stderr, "no reply from Brave: denied\n");
    Ok(())
}

#[test]
fn help_says_what_bx_is_for_and_every_command_has_a_line() {
    let CommandRunOutcome::Rendered { stdout, status, .. } = command(&["--help"]) else {
        panic!("--help prints");
    };
    assert_eq!(status, 0);
    assert!(
        stdout.starts_with("Search with Brave: besides web pages it finds places, news, images and videos, which a plain web search doesn't.\n"),
        "{stdout}"
    );
    for case in cases().iter().skip(1) {
        let row = stdout
            .lines()
            .find(|line| line.trim_start().starts_with(case.args[0]))
            .unwrap_or_else(|| panic!("{} has no row", case.args[0]));
        assert!(row.split_whitespace().count() > 2, "{row}");
    }
}

#[test]
fn a_bare_question_is_context_and_two_dashes_force_it() -> Outcome {
    assert_eq!(
        proposed(&["tides", "--max-tokens", "2048", "--threshold", "strict"])?,
        (
            "bx.context".to_owned(),
            json!({"q": "tides", "maximum_number_of_tokens": 2048, "context_threshold_mode": "strict"})
        )
    );
    assert_eq!(proposed(&["--", "web"])?.1, json!({"q": "web"}));
    assert_eq!(proposed(&["context", "tides"])?, proposed(&["tides"])?);
    Ok(())
}
