# Brave Search provider (`bx`)

Gives [Dekopon](https://github.com/dekopon-agents/dekopon) agents Brave's search commands. Besides web pages they find places, news, images and videos.

```console
$ bx places "coffee" --location "lisbon portugal"
Harbour Coffee
  1 Quay Street, Lisbon
  https://coffee.example/harbour
  id: loc-1=
```

| Command | Capability | Request to `https://api.search.brave.com` |
| --- | --- | --- |
| `bx "question"`, `bx context` | `bx.context` | `POST /res/v1/llm/context` |
| `bx web` | `bx.web` | `GET /res/v1/web/search` |
| `bx news` | `bx.news` | `GET /res/v1/news/search` |
| `bx images` | `bx.images` | `GET /res/v1/images/search` |
| `bx videos` | `bx.videos` | `GET /res/v1/videos/search` |
| `bx places` | `bx.places` | `GET /res/v1/local/place_search` |
| `bx pois` | `bx.pois` | `GET /res/v1/local/pois` |
| `bx descriptions` | `bx.descriptions` | `GET /res/v1/local/descriptions` |
| `bx suggest` | `bx.suggest` | `GET /res/v1/suggest/search` |
| `bx spellcheck` | `bx.spellcheck` | `GET /res/v1/spellcheck/search` |
| `bx answers` | `bx.answers` | `POST /res/v1/chat/completions` |

Each command is one request, billed by Brave, and is never retried. It prints ten short results at most: `--count N` asks for another number, and `--json` prints Brave's full reply. `bx --help` has examples, and `bx <command> --help` lists the flags. `bx -- web` asks the question "web".

Not supported: streamed answers, research mode, and Goggles from files or URLs. Brave's documentation gives no sources field for an answer that isn't streamed, so `bx answers` lists sources only when a reply has them.

## Set it up

The provider never sees the API key. The broker adds it to each request in the `X-Subscription-Token` header, which needs Dekopon 0.130.0 or newer.

In the broker's configuration, with the component in its provider set:

```yaml
capabilities:
  bx:
    constraints:
      timeoutMs: 30000
      http:
        allowedHosts: [api.search.brave.com]
        allowedMethods: [GET, POST]
        maxRequests: 1
        maxRequestBytes: 65536
        maxResponseBytes: 4194304
    capabilities:
      bx.context: {}
      bx.web: {}
      bx.news: {}
      bx.images: {}
      bx.videos: {}
      bx.places: {}
      bx.pois: {}
      bx.descriptions: {}
      bx.suggest: {}
      bx.spellcheck: {}
      bx.answers: {}

agents:
  researcher:
    credentials:
      bx: ["drn:secret:brave/search"]
```

In the secret map, list every capability you granted:

```yaml
secrets:
  - drn: drn:secret:brave/search
    source: { kind: secureFile, path: /etc/dekopon/brave-search-key }
    destinations: [api.search.brave.com]
    bindings:
      - id: brave-search
        capabilities: [bx.context, bx.web, bx.news, bx.images, bx.videos, bx.places, bx.pois, bx.descriptions, bx.suggest, bx.spellcheck, bx.answers]
        sink: httpHeader
        header: X-Subscription-Token
        allowedHosts: [api.search.brave.com]
        allowedMethods: [GET, POST]
        allowedPaths: [{ match: segmentPrefix, path: /res/v1 }]
        allowQuery: true
```

In the Cedar policy, for an agent people may already prompt:

```cedar
@id("researcher-searches")
permit(principal,
       action in Dekopon::Action::"bx:read-only",
       resource == Dekopon::Provider::"bx")
when { context.agent == "researcher" };
```

`dekopon-brokerd check` prints which capabilities get the key. For tests, `providerSettings.bx.baseUrl` sends the requests to another server; the grant and the secret map must allow its host.

## Build and test

Needs Rust 1.98.1 and wasm-tools 1.264.0. The tests run the built component against a local HTTPS server with made-up replies; nothing calls Brave.

```sh
./build.sh
DEKOPON_PROVIDER_COMPONENT="$PWD/brave-search-provider.wasm" cargo test --locked
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked --lib --target wasm32-unknown-unknown -- -D warnings
cargo deny --all-features check bans licenses sources advisories
```

CI and releases build with [provider-workflows](https://github.com/dekopon-agents/provider-workflows).

## License

MPL-2.0. The commands, flags and field names are adapted from Brave's [`brave-search-cli`](https://github.com/brave/brave-search-cli) (`bx`) at commit `5df7479f457e176baa250b2abad944f19628d0b8`; its license is in [LICENSE-MPL](LICENSE-MPL).
