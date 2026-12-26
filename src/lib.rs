// SPDX-License-Identifier: MPL-2.0
//! Brave Search for Dekopon agents: the search commands of Brave's `bx` at commit
//! 5df7479f457e176baa250b2abad944f19628d0b8 (MPL-2.0). The commands, flags and field names are
//! adapted from its src/main.rs; its networking, configuration and key handling are not copied.

mod error;
mod inputs;
mod operations;
mod rows;

use std::io::Write;

use dekopon_provider_sdk::provider::endpoint::Base;
use dekopon_provider_sdk::provider::{
    Capability, Http, Proposal, Provider, Settings, Stdout, Usage,
};
use dekopon_provider_sdk::{EffectKind, RiskLevel};
use serde::Deserialize;
use serde_json::Value;

use error::Error;
use inputs::{
    Answers, Context, Descriptions, Images, News, Places, Pois, Spellcheck, Suggest, Videos, Web,
};
use operations::{NOTHING_PIPED, Operation};

pub struct Brave;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BraveSettings {
    #[serde(default = "brave")]
    base_url: Base,
}

fn brave() -> Base {
    const { Base::from_static("https://api.search.brave.com") }
}

const ABOUT: &str = "Search with Brave: besides web pages it finds places, news, images and videos, which a plain web search doesn't.";

#[derive(clap::Parser)]
#[command(
    name = "bx",
    version,
    about = ABOUT,
    long_about = ABOUT,
    override_usage = "bx \"question\"\n       bx <command> ...",
    help_template = "{about}\n\n{usage-heading} {usage}\n\nCommands:\n{subcommands}{after-help}",
    after_help = "Examples:
  bx \"why is the sky blue\"
  bx news \"bridge repairs\" --freshness pw
  bx places \"coffee\" --location \"lisbon portugal\"

Each command is one paid request. Most searches show ten short results by default.
Check `bx <command> --help` to see whether it accepts --count N.
For `bx pois` and `bx descriptions`, pass only the ids you want from `bx places`.
Use --json for Brave's full reply. Quote the search. `bx \"question\"` takes the flags of `bx context`.",
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true,
    arg_required_else_help = true
)]
pub struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    question: Option<Context>,
}

#[derive(clap::Subcommand)]
enum Command {
    Context(Box<Context>),
    Web(Box<Web>),
    News(Box<News>),
    Images(Images),
    Videos(Box<Videos>),
    Places(Box<Places>),
    Pois(Pois),
    Descriptions(Descriptions),
    Suggest(Suggest),
    Spellcheck(Spellcheck),
    Answers(Box<Answers>),
}

impl Provider for Brave {
    const ID: &'static str = "bx";
    const COMMAND_WORDS: &'static [&'static str] = &["bx"];
    const DESCRIPTION: &'static str =
        "Brave Search: web pages, news, images, videos, places and answers";
    type Args = Args;
    type Capabilities = (
        Context,
        Web,
        News,
        Images,
        Videos,
        Places,
        Pois,
        Descriptions,
        Suggest,
        Spellcheck,
        Answers,
    );

    fn propose(args: Args, stdin_piped: bool) -> Result<Proposal<Self>, Usage> {
        match (args.command, args.question) {
            (Some(Command::Context(input)), _) => propose(*input, stdin_piped),
            (Some(Command::Web(input)), _) => propose(*input, stdin_piped),
            (Some(Command::News(input)), _) => propose(*input, stdin_piped),
            (Some(Command::Images(input)), _) => propose(input, stdin_piped),
            (Some(Command::Videos(input)), _) => propose(*input, stdin_piped),
            (Some(Command::Places(input)), _) => propose(*input, stdin_piped),
            (Some(Command::Pois(input)), _) => propose(input, stdin_piped),
            (Some(Command::Descriptions(input)), _) => propose(input, stdin_piped),
            (Some(Command::Suggest(input)), _) => propose(input, stdin_piped),
            (Some(Command::Spellcheck(input)), _) => propose(input, stdin_piped),
            (Some(Command::Answers(input)), _) => propose(*input, stdin_piped),
            (None, Some(question)) => propose(question, stdin_piped),
            (None, None) => Err(Usage::new(
                "give a question, as in `bx \"why is the sky blue\"`",
            )),
        }
    }
}

fn propose<O>(input: O, stdin_piped: bool) -> Result<Proposal<Brave>, Usage>
where
    O: Operation + Capability<Provider = Brave, Input = O>,
{
    input.check().map_err(|refused| Usage::new(refused.0))?;
    if input.reads_stdin() && !stdin_piped {
        return Err(Usage::new(NOTHING_PIPED));
    }
    Ok(Proposal::to::<O>(input))
}

fn run<O: Operation>(input: O, base: &Base, http: &Http, out: &mut Stdout) -> Result<(), Error> {
    input.check().map_err(Error::Refused)?;
    let input = input.with_stdin()?;
    input.check().map_err(Error::Refused)?;
    let response = http
        .send(operations::request(&input, base)?)
        .map_err(|error| Error::NoReply(error.code))?;
    if !(200..300).contains(&response.status) {
        return Err(Error::from_reply(&response));
    }
    let reply: Value = serde_json::from_slice(&response.body).map_err(Error::Reply)?;
    let printed = if input.json() {
        let mut body = response.body;
        body.push(b'\n');
        body
    } else {
        let mut rows = input.rows(&reply);
        rows.truncate(input.most_rows());
        if rows.is_empty() {
            b"No results.\n".to_vec()
        } else {
            rows::print(&rows).into_bytes()
        }
    };
    out.write_all(&printed).map_err(Error::Output)
}

macro_rules! capabilities {
    ($($name:ident $id:literal $description:literal;)+) => {$(
        impl Capability for $name {
            type Provider = Brave;
            const NAME: &'static str = $id;
            const DESCRIPTION: &'static str = $description;
            const EFFECT: EffectKind = EffectKind::ReadOnly;
            const RISK: RiskLevel = RiskLevel::Low;
            type Input = Self;
            type Needs = (Settings<BraveSettings>, Http);
            type Error = Error;

            fn run(input: Self, needs: Self::Needs, out: &mut Stdout) -> Result<(), Error> {
                let (settings, http) = needs;
                run(input, &settings.into_inner().base_url, &http, out)
            }
        }
    )+};
}

capabilities! {
    Context "context" "Passages from web pages that answer a question";
    Web "web" "Web pages";
    News "news" "News articles";
    Images "images" "Images and the pages they are on";
    Videos "videos" "Videos";
    Places "places" "Shops, restaurants and other places near a location";
    Pois "pois" "Places by id";
    Descriptions "descriptions" "AI-written descriptions of places by id";
    Suggest "suggest" "Ways to finish a partly typed search";
    Spellcheck "spellcheck" "The corrected spelling of a search";
    Answers "answers" "An AI-written answer to a question";
}

#[allow(unsafe_code)]
mod export {
    dekopon_provider_sdk::export!(super::Brave);
}
