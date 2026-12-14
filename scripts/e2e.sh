#!/usr/bin/env bash
# End-to-end test: launches a throwaway headless profile, serves tests/fixtures, and drives it.
#
#   scripts/e2e.sh                      # uses target/release/kitfox and firefox
#   KITFOX=~/.local/bin/kitfox BROWSER=zen scripts/e2e.sh
#
# Runs in its own runtime dir and port, so it does not touch a kitfox session you already have.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
KF="${KITFOX:-$here/target/release/kitfox}"
BROWSER="${BROWSER:-firefox}"
PORT="${PORT:-9333}"
HTTP_PORT="${HTTP_PORT:-8765}"

tmp="$(mktemp -d)"
export KITFOX_RUNTIME_DIR="$tmp/run"
export KITFOX_OVERLAY=1 # headless defaults to no overlay; force it on to test it stays out of snapshots
base="http://127.0.0.1:$HTTP_PORT"
pass=0
fail=0

cleanup() {
  "$KF" stop >/dev/null 2>&1 || true
  [[ -n "${http_pid:-}" ]] && kill "$http_pid" 2>/dev/null || true
  rm -rf "$tmp"
}
trap cleanup EXIT

ok() { pass=$((pass + 1)); printf '  ok   %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf '  FAIL %s\n' "$1"; [[ -n "${2:-}" ]] && printf '%s\n' "$2" | sed 's/^/       /' | head -20; return 0; }
has() { # has <name> <haystack> <needle>
  if grep -qF -- "$3" <<<"$2"; then ok "$1"; else bad "$1" "expected to find: $3"$'\n'"in: $2"; fi
}
hasnt() {
  if grep -qF -- "$3" <<<"$2"; then bad "$1" "did not expect: $3"; else ok "$1"; fi
}
kf() { "$KF" "$@" 2>&1; }

[[ -x "$KF" ]] || { echo "kitfox binary not found at $KF (build with cargo build --release or set KITFOX)"; exit 2; }

echo "kitfox e2e: $KF, browser=$BROWSER, port=$PORT"
python3 -m http.server "$HTTP_PORT" --bind 127.0.0.1 --directory "$here/tests/fixtures" >/dev/null 2>&1 &
http_pid=$!
sleep 0.7

out=$(kf launch --browser "$BROWSER" --profile-dir "$tmp/profile" --headless --port "$PORT" \
  --viewport 1000x800 --url "$base/form.html")
has "launch" "$out" "BiDi on 127.0.0.1:$PORT"

out=$(kf status)
has "status shows page" "$out" "kitfox form"

snap=$(kf snapshot)
has "snapshot header" "$snap" "page: kitfox form"
has "heading" "$snap" "# Order a fondue"
has "inline link with ref" "$snap" "[terms @e"
has "textbox with label" "$snap" 'textbox "Name"'
has "email type" "$snap" '(email)'
has "select with options" "$snap" '{Gruyere|Vacherin|Raclette}'
has "checkbox state" "$snap" 'checkbox "Subscribe to news" [unchecked]'
has "radio checked" "$snap" 'radio "Large" [checked]'
has "button" "$snap" 'button "Send order"'
has "pointer-cursor div is clickable" "$snap" 'clickable "Open the menu card"'
hasnt "display:none skipped" "$snap" "secret hidden text"
hasnt "sr-only skipped" "$snap" "screen reader only text"
hasnt "offscreen skipped" "$snap" "parked offscreen text"
hasnt "overlay not in snapshot" "$snap" "Claude"

out=$(kf eval '!!document.getElementById("__kf_host")')
has "overlay present in page" "$out" "true"
out=$(kf eval 'typeof window.__kf + "/" + typeof window.__kfrt + "/" + typeof window.__kfRefs')
has "kitfox globals invisible to page scripts" "$out" '"undefined/undefined/undefined"'

vp=$(kf snapshot --viewport-only)
hasnt "viewport-only drops below-the-fold" "$vp" "No refunds"
has "full snapshot has below-the-fold" "$snap" "No refunds after the cheese has melted."

small=$(kf snapshot --max-chars 200)
has "truncation marker" "$small" "[... truncated at 200 chars"

name_ref=$(grep -o '@e[0-9]* textbox "Name"' <<<"$snap" | cut -d' ' -f1)
out=$(kf type "$name_ref" "raclette")
has "type by ref" "$out" 'typed "raclette" into "Name"'
out=$(kf type "$name_ref" "Elyes")
out=$(kf eval 'document.getElementById("name").value')
has "type replaces content" "$out" '"Elyes"'
out=$(kf type '#email' 'fox@example.com')
has "type by css" "$out" 'typed "fox@example.com"'
out=$(kf type 'Password' 'hunter2')
has "type by label text, password masked" "$out" 'typed "***"'
out=$(kf snapshot)
has "password value masked in snapshot" "$out" 'textbox "Password" (password) = "***"'
hasnt "password never shown" "$out" "hunter2"
out=$(kf type 'Cheese' 'Raclette')
has "select option" "$out" 'selected "Raclette" in "Cheese"'
out=$(kf click 'Subscribe to news')
has "click checkbox by text" "$out" "clicked checkbox"
out=$(kf type 'textarea' $'line one\nline two' --append)
out=$(kf click 'Send order')
has "click button by text" "$out" 'clicked button "Send order"'
out=$(kf wait 'Thanks, Elyes' --timeout 5)
has "wait for text" "$out" "found"
out=$(kf snapshot)
has "form result" "$out" "Thanks, Elyes! Raclette, size l, news yes, notes: line one line two"

out=$(kf click 'css:#counter-btn'; kf click 'css:#counter-btn')
out=$(kf eval 'document.getElementById("counter-btn").textContent')
has "css click twice" "$out" '"Clicked 2"'
out=$(kf click "$(grep -o '@e[0-9]* clickable' <<<"$snap" | cut -d' ' -f1)")
out=$(kf eval 'document.getElementById("card").textContent')
has "clickable div ref" "$out" '"Card opened"'

out=$(kf eval 'const a = 2; return a * 21')
has "eval statements" "$out" "42"
out=$(kf eval '[1,2].map(x => x * 2)')
has "eval expression" "$out" "4"
out=$(kf eval 'throw new Error("boom")' || true)
has "eval error surfaces" "$out" "boom"

out=$(kf scroll bottom)
has "scroll bottom" "$out" "scroll bottom"
vp=$(kf snapshot --viewport-only)
has "viewport-only after scroll" "$vp" "No refunds"
out=$(kf scroll top)

out=$(kf press Tab)
has "press" "$out" "pressed Tab"
out=$(kf press 'Hyper+x' || true)
has "bad key rejected" "$out" "unknown key"

out=$(kf goto "$base/form.html")
has "goto" "$out" "kitfox form"
out=$(kf click '@e3' || true)
has "stale ref after navigation" "$out" "unknown ref @e3"
out=$(kf click 'Nonexistent thing xyz' || true)
has "missing target error" "$out" "nothing matches"

# Firefox allows one BiDi session: a second client must get a clear message.
out=$(KITFOX_RUNTIME_DIR="$tmp/run2" "$KF" --endpoint "127.0.0.1:$PORT" status 2>&1; \
  KITFOX_RUNTIME_DIR="$tmp/run2" "$KF" --endpoint "127.0.0.1:$PORT" snapshot 2>&1 || true)
has "second session refused with guidance" "$out" "another WebDriver BiDi session is already active"

# the running daemon would be reused, so check the endpoint guard on a fresh runtime dir
out=$(KITFOX_RUNTIME_DIR="$tmp/run3" "$KF" --endpoint 10.1.2.3:9222 snapshot 2>&1 || true)
has "remote endpoint refused" "$out" "refusing non-loopback endpoint"

out=$(kf shot --out "$tmp/s.png")
has "screenshot" "$out" "1000x800"
[[ "$(head -c 4 "$tmp/s.png" | od -An -c | tr -d ' ')" == *PNG* ]] && ok "png written" || bad "png written"

if command -v ffmpeg >/dev/null; then
  kf record start --out "$tmp/r.mp4" --fps 10 >/dev/null
  kf click 'css:#counter-btn' >/dev/null
  sleep 1
  out=$(kf record stop)
  has "record to mp4" "$out" "wrote $tmp/r.mp4"
  [[ -s "$tmp/r.mp4" ]] && ok "mp4 not empty" || bad "mp4 not empty"
fi

out=$(kf bench --runs 3)
has "bench" "$out" "fewer tokens"

out=$(printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"e2e","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"snapshot","arguments":{"viewport_only":true}}}' | "$KF" mcp)
has "mcp initialize" "$out" '"name":"kitfox"'
has "mcp tools/list" "$out" '"name":"snapshot"'
has "mcp snapshot call" "$out" 'page: kitfox form'

pid=$(grep -o '"pid": [0-9]*' "$KITFOX_RUNTIME_DIR/state.json" | grep -o '[0-9]*')
out=$(kf stop)
has "stop" "$out" "session ended"
sleep 0.5
if kill -0 "$pid" 2>/dev/null; then bad "browser exited"; else ok "browser exited"; fi
out=$(kf status)
has "status after stop" "$out" "not running"

echo
echo "e2e: $pass passed, $fail failed"
[[ $fail -eq 0 ]]
