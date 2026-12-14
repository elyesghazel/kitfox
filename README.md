<p align="center"><img src="assets/logo.svg" width="128" alt="kitfox, a pixel-art fox head"></p>
<h1 align="center">kitfox</h1>
<p align="center"><b>Watch your agent browse. Up to 94% fewer tokens, 3-5x faster page reads.</b><br>
A text-snapshot CLI for Firefox, Zen, LibreWolf and Floorp over native WebDriver BiDi,<br>
with a visible agent cursor and a safe profile by default. One Rust binary.</p>
<p align="center">
<img src="https://img.shields.io/badge/license-MIT-ff8a4c" alt="MIT license">
<img src="https://img.shields.io/badge/rust-1.88%2B-ff8a4c" alt="Rust 1.88+">
<img src="https://img.shields.io/badge/tokens-up%20to%2094%25%20fewer%20than%20screenshots-ff8a4c" alt="up to 94% fewer tokens than screenshots">
<img src="https://img.shields.io/badge/page%20reads-3--5x%20faster-ff8a4c" alt="page reads 3 to 5 times faster than screenshots">
</p>

<p align="center"><img src="docs/2048.gif" width="560" alt="An agent plays 2048 through kitfox, with its own cursor and captions drawn into the page"></p>

kitfox talks to the browser's native WebDriver BiDi protocol: no Selenium, no geckodriver, no Node.

kitfox gives the agent a compact text snapshot of the page instead of a screenshot. Every interactive element
gets a ref like `@e12` that the next command can click or type into. An optional overlay draws an agent cursor
and short captions into the page, so a person watching can follow what the agent does.

```
$ kitfox snapshot
page: kitfox form
url: http://127.0.0.1:8765/form.html
view: 1280x720, scroll 0 of 1899 (4 screens), 12 refs
---
# Order a fondue
Fill in the form. Read the [terms @e1] first.
[@e2 textbox "Name" placeholder="Your name" [required]] [@e3 textbox "Email" (email)] [@e4 textbox "Password" (password)] [@e5 combobox "Cheese" = "Gruyere" {Gruyere|Vacherin|Raclette}]
@e6 checkbox "Subscribe to news" [unchecked]
Size
@e7 radio "Small" [unchecked]
@e8 radio "Large" [checked]
@e9 textbox "Notes"
@e10 button "Send order"
...
$ kitfox type @e2 Ada && kitfox type Cheese Raclette && kitfox click "Send order"
```

## See it

<table>
<tr>
<td width="46%"><img src="docs/overlay.jpg" alt="2048 in Zen with the agent cursor, a caption and key hints drawn by the overlay"></td>
<td><img src="docs/snapshot.png" alt="A kitfox snapshot of a form: refs like @e2 for every field and button"></td>
</tr>
<tr>
<td><sub>What a person sees: the overlay shows where the agent points and what it does next.</sub></td>
<td><sub>What the agent reads: plain text with a ref for everything it can act on.</sub></td>
</tr>
</table>

## Why

- **Cheap to read.** On simple pages a snapshot costs about a tenth of the tokens of a screenshot, and it is
  3 to 5 times faster to take. Numbers below.
- **Firefox-family browsers.** Most agent browser tools speak only the Chrome DevTools Protocol. kitfox uses
  WebDriver BiDi, which Firefox and its forks ship built in.
- **Safe by default.** kitfox uses its own agent profile, not your everyday one. The page cannot see kitfox,
  and the endpoint stays on loopback unless you opt out.
- **Watchable.** The overlay shows where the agent points and what it is about to do. Clicks still go to the
  page, never to the overlay.

## Install

You need Rust 1.88 or newer and a Firefox-family browser.

```
git clone <this repo> && cd kitfox
cargo install --path .        # or: cargo build --release && cp target/release/kitfox ~/.local/bin/
```

`kitfox record` also needs `ffmpeg` on the PATH.

## Quickstart

```
kitfox profiles                         # what is installed, which profiles are in use
kitfox launch --url https://example.org # starts a browser with kitfox's own profile
kitfox snapshot                         # read the page
kitfox click @e1                        # act on a ref from the last snapshot
kitfox type Email a@b.c --submit     # targets can be visible text too
kitfox snapshot --viewport-only         # just what is on screen
kitfox stop                             # end the session and close the browser
```

Each command connects to a small background daemon, which starts on its own and owns the one BiDi session.
Running `kitfox stop`, or leaving it idle for 30 minutes, ends the session cleanly.

## Commands

| Command | What it does |
|---|---|
| `profiles` | List Firefox, Zen, LibreWolf and Floorp profiles and show which are in use |
| `launch` | Start a browser with remote debugging. Flags: `--browser`, `--profile`, `--profile-dir`, `--url`, `--headless`, `--viewport 1280x800`, `--restart` |
| `attach` | Use a browser that already runs with `--remote-debugging-port` |
| `status` / `stop` | Show the session, or end it (`--keep-browser` leaves the browser open) |
| `tabs` | List tabs; `--select N`, `--new [URL]`, `--close N` |
| `goto URL` / `back` | Navigate and wait for the load |
| `snapshot` | Text snapshot with refs. `--viewport-only`, `--max-chars N` (default 8000, 0 = no limit), `--json`, `--hrefs` |
| `click TARGET` | Click `@e3`, a CSS selector, or visible text. Force one kind with `css:` or `text:` |
| `type TARGET TEXT` | Replace a field's content (`--append` to add, `--submit` for Enter); picks the option in a `<select>` |
| `press KEYS` | `Enter`, `Tab`, `ArrowDown` or `down`, `Control+a`, `Shift+Tab`, `F5`, several at once |
| `scroll [DIR]` | `up`, `down`, `top`, `bottom`, `left`, `right`, or `--to TARGET` |
| `eval JS` | Run JavaScript in the page and print the JSON result |
| `shot` | Screenshot, for when pixels really matter. `--full`, `--jpeg 80`, `-o file` |
| `wait WHAT` | Wait for text or `css:selector` to appear, or with `--gone` to disappear |
| `say TEXT` / `overlay on\|off` | Show a caption; switch the overlay for this session |
| `record start -o out.mp4` / `record stop` | Record the tab to MP4 with ffmpeg |
| `bench` | Measure snapshot vs screenshot size, speed and estimated tokens on the current page |
| `mcp` | Run as an MCP server on stdio |

Action commands take `--say "..."` to replace the automatic overlay caption. Refs stay valid until the next
snapshot.

### Reading a snapshot

```
@e26 link "Talk" -> /wiki/Talk:Octopus               a link with its target
@e9 link "Evolution"                                 href left out: it only repeats the name (--hrefs keeps it)
[Tokyo @e39]                                         a link inside running text
[@e3 textbox "Email" (email) = "a@b.c" [required]]   a field inside running text: role, name, type, value, states
@e4 textbox "Password" (password) = "***"            password values are never printed
@e5 combobox "Cheese" = "Gruyere" {Gruyere|...}      selects list their first 12 options
- item / # heading / a | b | c                       list items, headings, table rows
```

Hidden elements are left out: `display:none`, `visibility:hidden`, `opacity:0`, `aria-hidden`,
screen-reader-only text, off-screen content and closed `<details>` bodies. Shadow DOM is walked. Long pages end
with a `[... truncated ...]` line that says how to see more.

## Profiles and safety

- **Which browser.** `launch --browser auto` (the default) picks, in this order: (1) your system default
  browser, from `xdg-settings get default-web-browser` or `xdg-mime query default x-scheme-handler/https`, if it
  is Zen, Firefox, LibreWolf or Floorp and installed; (2) a Firefox-family browser that is running right now;
  (3) the first installed of zen, firefox, librewolf, floorp. `launch` prints the pick and the reason in its
  first line. Pass `--browser NAME` to override.
- **Own profile by default.** `launch` uses `~/.local/share/kitfox/profile/<browser>`, a profile only kitfox
  uses. Log in there once and the cookies stay for the next session.
- **Real profiles on request.** `--profile NAME` uses one of yours (see `kitfox profiles`). The first time,
  kitfox warns that the agent can see everything that profile is logged into.
- **Profile lock.** A profile can only be open in one browser at a time. If it is already open, `launch` says
  so and stops. `--restart` asks that browser to quit, then relaunches it with remote debugging.
- **Loopback only.** BiDi means full control of the browser. kitfox refuses endpoints that are not
  `127.0.0.1`, `::1` or `localhost` unless you pass `--allow-remote`. For a remote browser, an SSH tunnel is
  the better choice.
- **Invisible to the page.** The snapshot code, the refs and the overlay live in an isolated script realm.
  Page scripts cannot see or call them.
- **Private files.** The daemon socket and state live in `$XDG_RUNTIME_DIR/kitfox` (mode 0700, socket 0600).
  Set `KITFOX_RUNTIME_DIR` to change the location.

## Overlay

In headed mode the overlay is on by default. It shows a soft glow around the viewport, a cursor labelled with
the agent's name (`--agent-name`), a ring around the target and a short caption such as `click "Send order"` or
`type "Ada"`. Key presses show up as key caps.

- Turn it off with `--no-overlay`, `KITFOX_OVERLAY=0` or `kitfox overlay off`.
- It uses `pointer-events: none` inside a closed shadow root, so it never catches a click.
- Snapshots skip it, and page scripts cannot reach it.
- `kitfox say "Looking for the price"` or `--say` on any action sets the caption yourself.

## MCP

```json
{
  "mcpServers": {
    "kitfox": { "command": "kitfox", "args": ["mcp"] }
  }
}
```

Tools: `launch`, `status`, `stop`, `tabs`, `select_tab`, `goto`, `back`, `snapshot`, `click`, `type`, `press`,
`scroll`, `eval`, `screenshot` (returns an image), `wait`, `say`. They map 1:1 to the CLI commands and share the
same daemon, so you can watch or step in from a terminal while an MCP client drives.

## Measured: snapshot vs screenshot

![Bar chart: tokens and read time, snapshot vs screenshot, on three pages](docs/bench.png)

Measured with `kitfox bench --runs 10` on 2026-12-14. Setup: Zen 1.25.1b (Firefox engine), headed, viewport
1280x720 CSS px at DPR 1, overlay off. Machine: Arch Linux laptop, Intel i5-8250U, kernel 6.18 LTS. Times are
the median and p95 of 10 runs after a warm-up.

| Page | `snapshot --viewport-only` | full `snapshot` | PNG screenshot (viewport) |
|---|---|---|---|
| [Wikipedia: Octopus](https://en.wikipedia.org/wiki/Octopus), 30711 px tall (43 screens) | 16.8 / 77.8 ms, 3945 chars, ~1233 tok | 182.1 / 248.4 ms, 96293 chars, ~30092 tok | 61.1 / 105.4 ms, 194.5 KB, ~1229 tok |
| 2048 game (local), 2 screens | 5.0 / 6.1 ms, 229 chars, ~72 tok | 6.0 / 6.7 ms, 652 chars, ~204 tok | 19.2 / 24.4 ms, 52.6 KB, ~1229 tok |
| Order form (`tests/fixtures/form.html`), 4 screens | 4.6 / 7.7 ms, 504 chars, ~158 tok | 4.1 / 10.4 ms, 627 chars, ~196 tok | 22.9 / 28.7 ms, 32.5 KB, ~1229 tok |

| Page | Viewport snapshot vs one screenshot | Full snapshot vs screenshots of every screen | Speed (viewport snapshot vs screenshot, median) |
|---|---|---|---|
| Wikipedia: Octopus | about the same (+0%) | 43% fewer tokens | 3.6x faster |
| 2048 | 94% fewer tokens | 92% fewer tokens | 3.8x faster |
| Order form | 87% fewer tokens | 96% fewer tokens | 5.0x faster |

Token counts are **estimates**, not tokenizer output. Images use `ceil(width * height / 750)`, Anthropic's
published approximation. Text uses `chars / 3.2`. Sizes and times are measured.

What this means: on apps, forms and games the snapshot is roughly 10x cheaper. On a dense text page the viewport
snapshot costs about as much as a screenshot. It also carries the exact text, link targets as refs and the full
page on request, which an image does not. If the agent only needs to look, `shot` is still there.

Run `kitfox bench --url <page>` to measure your own pages.

## Demos

Both clips were recorded with `kitfox record` against a real browser, driven by the CLI through the daemon.

- **2048** ([docs/2048.mp4](docs/2048.mp4), 44 s). `examples/play_2048.rs` reads the board with an `eval`
  request and presses arrow keys, both through the daemon socket. It uses a small expectimax search, and the overlay
  shows each move.
- **Wikipedia race** ([docs/wikipedia-race.mp4](docs/wikipedia-race.mp4), 23 s). Go from
  [Octopus](https://en.wikipedia.org/wiki/Octopus) to [Tokyo](https://en.wikipedia.org/wiki/Tokyo), clicking
  links only. An agent (Claude) played it from `kitfox snapshot` output alone, one hop at a time. Wikipedia
  opens with a fundraising banner, so the first move is a click on its `Close` button (`@e7` in the snapshot);
  the clip starts right after that. The Octopus
  page has no link to Japan or Tokyo. It does link to Katsushika Hokusai. Hokusai was born in Edo, the old name of Tokyo. His infobox reads
  `(Present-day [Tokyo @e47], Japan)`, so the agent clicked `@e47`. That is 2 clicks, the minimum without a
  direct link.

## Alternatives

kitfox is not the only way to give an agent a browser. Honest pointers, as of December 2026:

| Project | Good if you want | How kitfox differs |
|---|---|---|
| [agent-browser](https://github.com/vercel-labs/agent-browser) (Vercel) | the most popular CLI with refs, Chrome first, with a Firefox engine | kitfox is Firefox-family first, picks real profiles, shows a visible agent overlay and records on Firefox |
| [Mozilla's Firefox MCP server](https://github.com/mozilla/firefox-mcp) | the official, MCP-only route (Node, Selenium) | kitfox is a single binary with a CLI as well as MCP |
| [browser-control](https://github.com/rickardp/browser-control) | a Rust CLI and MCP server over CDP and BiDi | kitfox adds the overlay, recording and profile handling |
| [foxhand](https://github.com/hamb1y/foxhand) | your real signed-in Firefox tabs through an extension, with an AI cursor | kitfox needs no extension and drives its own profile over BiDi |

What kitfox adds on top: a watchable overlay (second cursor, ring, captions), built-in recording, a safe agent
profile with `--profile` to pick a real one, and Zen, LibreWolf and Floorp as first-class browsers. The token and
speed gains are against screenshots, not against other text-snapshot tools.

## Browser support

| Browser | Status |
|---|---|
| Firefox | Tested (161, Linux): e2e suite 57/57 headless |
| Zen | Tested (1.25.1b, Linux): headed, overlay, recording, benchmarks |
| LibreWolf | Should work (same engine and flags), detected by `profiles`; not tested yet |
| Floorp | Should work (same engine and flags), detected by `profiles`; not tested yet |
| macOS | Paths for app bundles and profiles are in place; not tested yet |
| Windows | Not supported (the daemon uses a unix socket) |
| Chrome, Chromium, Edge, Brave | Roadmap: a CDP backend behind the same `Backend` trait (`src/backend.rs` lists the BiDi to CDP mapping) |

## Troubleshooting

**"another WebDriver BiDi session is already active"**. Firefox allows exactly one BiDi session per browser.
Most likely another kitfox daemon, another tool, or a crashed client still holds it. Run `kitfox stop`. If
another tool holds the session, close it or restart the browser. kitfox always ends its session on `stop`, on
idle timeout and on SIGTERM, SIGINT or SIGHUP.

**"profile is in use"**. The profile is open in a browser without remote debugging. Close that window, run
`launch --restart`, or leave `--profile` out to use the agent profile.

**"port 9222 is busy"**. Something already listens there. If it is a browser with remote debugging, use
`kitfox attach`. Otherwise pick another port with `launch --port 9333`.

**"did not open port 9222 within 40 s"**. Firefox-family browsers sometimes restart themselves right after
start (crash recovery, first run), so `launch` keeps waiting even when the first process exits with status 0,
and only fails fast on a non-zero exit. A lock left by a killed browser is removed on the next `launch`, but
only when no process uses that profile. If it still times out, the error shows the tail of the browser log;
check for another browser holding the profile (`.parentlock`) and run `kitfox stop`.

**"kitfox is not running"**. No session yet. Run `kitfox launch` or `kitfox attach`. The daemon log is at
`$XDG_RUNTIME_DIR/kitfox/daemon.log`, the browser's output at `browser.log` next to it.

**Commands act on the wrong tab in Zen**. Zen keeps hidden `about:blank` tabs that also report as visible.
kitfox prefers the visible tab with real content. Use `kitfox tabs` and `kitfox tabs --select N` to be explicit.

**Zen opens a small "Little Zen" window**. Zen opens a URL given on its command line in that popup window.
kitfox never passes one: `launch --url` starts the browser on a blank page and navigates over BiDi, so you get
a normal window. If you start Zen yourself for `attach`, leave the URL off the command line. `--headless` runs
without any window.

**Snapshot is cut off**. Raise `--max-chars`, use `--max-chars 0` for no limit, or scroll and use
`--viewport-only`.

## Development

```
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
scripts/e2e.sh                  # headless end-to-end run against a real browser (BROWSER=firefox|zen, KITFOX=path)
kitfox launch --url http://127.0.0.1:8048/ && cargo run --release --example play_2048 -- 300 60   # moves, ms per move
```

`scripts/e2e.sh` serves `tests/fixtures/form.html`, uses a throwaway profile and port 9333, and covers
snapshot, click, type, select, keys, scroll, wait, eval, isolation from page scripts, the one-session guard, the
loopback guard, recording, bench and MCP.

## License

MIT, see [LICENSE](LICENSE).
