## FEATURE: Streamed HTTP responses and Server-Sent Events: `http.open` returns once a response's headers arrive, its body read piece by piece and as SSE events; a milestone of v18 (310)

**Status:** approved 2026-12-04, with its security review (the user). Asked for by the user (2026-12-04): streaming model APIs, which answer over HTTPS with `text/event-stream` and send tokens as they are generated; `line()` added at review (the user, 2026-12-04) so line-based streams (NDJSON: Ollama, Kubernetes `watch`, Docker) work too.

## OBJECTIVE
A program prints a model's answer as it is generated:

```lugha
import std.http;
import std.json;

fun main(console: Console, net: Net, env: Env) {
    let key = env.get("API_KEY").unwrap_or("");
    let body = """json
        {{"model": "a-model", "stream": true, "max_tokens": 256,
         "messages": [{{"role": "user", "content": "Say hello"}}]}}
        """;
    let headers = Map { "content-type": "application/json", "x-api-key": key };
    let mut s = match http.open(net, "POST", "https://api.example.com/v1/messages", headers, body.to_bytes()) {
        .Ok(s) => s,
        .Err(e) => {
            console.eprintln("failed: {e}");
            return;
        }
    };
    defer s.close();
    if s.status != 200 {
        console.eprintln("{s.status}: {s.text().unwrap_or("")}");
        return;
    }
    while let .Ok(.Some(ev)) = s.event() {
        if ev.event == "content_block_delta" {
            console.print(delta_text(ev.data).unwrap_or(""));
        }
    }
    console.println("");
}

/** The text of `{"delta": {"text": "…"}}`. */
fun delta_text(data: string): Option<string> {
    let v = json.parse(data).ok()?;
    json.as_text(json.get(json.get(v, "delta")?, "text")?)
}
```

The words appear as the server sends them, not all at the end. Raw pieces are read the same way, `while let .Ok(.Some(piece)) = s.read() { … }`, for a large download or any other streamed body, and lines with `s.line()`, for a server sending one JSON object per line (NDJSON, as Ollama, Kubernetes `watch` and Docker do).

Today `http.request` returns only when the whole body has arrived (at most 16 MiB, all in memory), so a streamed answer shows up at once, at the end, or fails when the request's deadline passes first.

## CONTEXT
- **Read first:** the spec's section 6, `std.http` (milestone 111 and after) and `std.tls`; `src/std/http.la` (`exchange`, `read_response`, `Limits`, `failure`), `src/std/http_wire.la` (`Reader`: `fill`, `line`, `exact`, `body`, `chunked`; the deadline); `src/std/tls.la` (`Options`); `tests/http.rs` (a client against a raw `TcpListener`), `tests/tls.rs`.
- **Creates:** `src/std/http_stream.la`, the internal `std.$http_stream` (`Stream`, `Event`, `open`, `open_with`), `src/std/http_client.la` (`std.$http_client`: sending a request and reading a response's head, shared with `request`) and `src/std/http_limits.la` (`std.$http_limits`: `Limits`, moved), all re-exported by `std.http` (found during the build: a module can't be imported both privately and publicly, and `http.la` would pass 500 lines); `tests/http_stream.rs`; `tests/common/http.rs`, the `Case` and `read_request` helpers `tests/http.rs` has today, shared by both files (moved, not changed).
- **Changes:** `src/std/http.la` (`open`, `open_with`, `Stream`, `Event`; `exchange` split so the request half is shared), `src/std/http_wire.la` (the chunked reader gives one chunk at a time; `chunked` is built on it, unchanged in what it returns); the spec (section 6's `std.http`, §11, the change list); the skill's library page for `std.http`; CHANGELOG.
- **Decisions:** decision 197 (`std.http`: limits on everything read from the other side, failures as values) and `std.tls`'s (always verify, OpenSSL 3.2+) are followed. None open applies.

## REQUIREMENTS

### Must Do
**Opening**
- `http.open(net, method, url, headers, body): Result<Stream, string>` sends the request as `request` does (`http://` or `https://`, verified as always) and returns when the response's status line and headers have arrived, `1xx` responses skipped. Its failures are `request`'s: `bad URL`, connection errors, `timed out`, `malformed response`.
- `http.open_with(net, method, url, headers, body, limits, opts: tls.Options)`: `limits` for the status line, the headers, one event and the timeout; `opts` for what to trust and the address to connect to, as `request_tls_with` takes them. `open` is `open_with` with `http.limits()` and `tls.options()`.
- The request always says `accept-encoding: identity` unless the caller set `accept-encoding`; nothing is decompressed (the body is what the server sent).

**The stream**
- `Stream` has `status: i64` and `headers: Map<string, string>` (names in lower case), and `header(name): Option<string>`, as `Response` has.
- `s.read(): Result<Option<u8[]>, string>`: the body's next bytes as they arrive, at most 65536 at a time; `None` once the body has ended. The framing is the server's: `chunked` is decoded (one piece is at most one chunk's worth), `content-length` stops after that many bytes, and neither reads to the connection's end. `HEAD`, `204` and `304` have no body.
- `s.line(): Result<Option<string>, string>`: the body's next line, without its end (`\n`, `\r\n` or `\r`), as soon as it is complete; a last line without an end is returned at the body's end; `None` after it. A line is at most `limits.body` bytes (`Err("line too long")`) and must be UTF-8 (`Err("malformed line")`).
- `s.event(): Result<Option<Event>, string>`: the next Server-Sent Event, parsed from the body by the WHATWG rules: lines end in `\r\n`, `\n` or `\r`; a line starting `:` is a comment; `field: value` loses one space after the colon; `data` lines are joined with `\n`; `event`, `data`, `id` and `retry` are kept and other fields ignored; a blank line ends an event; an event with no `data` is not returned (the standard's rule); a byte-order mark at the start is skipped. `None` at the body's end; an unfinished event there is dropped, as the standard says.
- `Event` is `{ event: string, data: string, id: string, retry: Option<i64> }`: `event` is `"message"` when the server names none; `id` is the last id seen in the stream, as a browser keeps it; `retry` only when the event set a valid one.
- `s.text(): Result<string, string>`: the rest of the body as UTF-8, at most `limits.body` bytes: an error answer's message (`400`, `429`, `529`) read in one call.
- **Time:** `limits.timeout_ms` is how long `open` waits for the connection and the headers, and how long each `read` or `event` waits for the next bytes, starting again whenever some arrive. A model that thinks for a minute between tokens needs a longer timeout (`open_with`), or a server that sends comments or pings meanwhile, as model APIs do. Past it, `Err("timed out")`, and the stream is closed.
- **Size:** no limit on a stream's total length. One chunk-size line is at most 1024 bytes (as today); one line (`line`, or an SSE line) and one event's `data` are at most `limits.body` bytes (1 MiB by default), else `Err("event too large")`.
- **Closing:** the stream closes its connection when its body ends, on any error, and on `s.close()`. Nothing closes a connection but these (section 6's rule for `Conn`), so a stream not read to its end is closed with `defer s.close()`; `close` twice, or after the end, does nothing.
- **Mixing:** `read`, `line`, `event` and `text` share one buffer: bytes one has taken aren't seen by the next. Each is an `Err` (`"stream closed"`) after `close`, and `Ok(None)` after the body's end.
- The response's bytes are never trusted: every length is checked, malformed framing is `Err("malformed response")`, and invalid UTF-8 in an event is `Err("malformed event")`.

### Must NOT Do
- **A streaming server** (a handler sending its body in pieces, SSE from Lugha): the next PRP, if wanted; this one is the client.
- **Streaming a request's body** upward: model requests are small; `body: u8[]` stays.
- **Reconnecting** with `Last-Event-ID` and `retry`, as a browser's `EventSource` does: a model's answer can't be resumed, so a client decides itself; `id` and `retry` are given to it.
- **Decompression** (`gzip`, `br`): `accept-encoding: identity` asks for none; a decompressor is C or a large Lugha module, and a PRP of its own.
- **Keeping connections open** between requests, HTTP/2, or WebSockets: one request per connection, as today.
- **A model API client** (`std.anthropic`, `std.openai`): providers change their APIs; a package does this, on `open` and `event`.

## DESIGN
- **Where.** `Stream` holds the `Reader` (connection, buffer, deadline), the framing (`Chunked { left }`, `Length { left }`, `ToEnd`, `Done`), the SSE state (the last id) and `closed`. `read` takes what is buffered or `fill`s once, within the framing; `event` reads lines through the framing (a line may span chunks) and parses them. Each call sets `reader.deadline = now + timeout_ms` before waiting, so the timeout runs from the last bytes.
- **`exchange` split.** Its first half (URL, connect, write the request) becomes `send_request`, shared by `request` and `open`; `request`'s behaviour doesn't change, and `tests/http.rs` is the proof.
- **`http_wire`.** Unchanged but for `Limits` moving out: the stream reads chunk-size lines with `Reader.line` and `hex` itself.
- **SSE parsing** is pure Lugha over the bytes `read` gives, with unit tests through `lughac test` cases in `tests/http_stream.rs` against a raw `TcpListener` that sends events slowly, in odd splits (a line cut mid-way, `\r` and `\n` in different chunks).
- **Diagnostics:** none new; all failures are `Err` strings, as `std.http`'s are.
- **Security (for the user's review):** bytes from a server, read only through `http_wire`'s bounded reads: chunk-size lines at most 1024 bytes and 15 hex digits (as today), one SSE line and one event's data at most `limits.body`, each `read` at most 65536 bytes, a timeout on every wait. No C, no `unsafe`, no dependency; TLS as `request` does it (always verified). A stream holds one connection until closed: a program that opens many without closing them runs out of descriptors, as with `Conn` today.
- **Decisions made in discovery (mine, for review):**
  1. **`open` returns at the headers**, the status checked by the caller, over a callback per piece: the caller's own loop can stop, `break`, `return` or `select`, and the status is seen before any body.
  2. **SSE inside `std.http`** (`s.event()`), not a `std.sse` module: SSE exists only over HTTP, and one import serves a model API.
  3. **The timeout is idle time**, not a deadline for the whole stream: a model's answer may take minutes while bytes keep coming.
  4. **`Result<Option<…>>`** from `read` and `event` (`Ok(None)` at the end), as `Reader.line` does and as `while let .Ok(.Some(x))` reads; a failure and the end stay apart.
  5. **`accept-encoding: identity`**: a server compressing a stream we can't decode would be a silent failure.
  6. **No total size limit**, per-piece limits instead: a stream's length is the point; memory stays bounded by `limits.body` per event.
  7. **`open_with` takes both `limits` and `tls.Options`**, one function, over `request`'s four variants: fewer names, and a caller of a streaming API usually sets the timeout.
  8. **The stream closes itself** at its end and on errors, so the common loop needs no `close`; `defer s.close()` covers leaving early.
  9. **`text()` for error bodies**, since a `429` or `400` from a model API carries its reason as JSON.
  10. **Three readers, one buffer** (`read`, `line`, `event`): bytes, line-based formats and SSE are the shapes servers stream; `line` is what `event` is built on, so it costs little.

## TESTS
- [ ] **Framing** (`tests/http_stream.rs`, a raw `TcpListener` server writing with pauses): `chunked` pieces arrive one by one before the body ends (the program prints each with a marker, and the server waits for the client's read of the first before sending the second, proving no buffering to the end); `content-length` stops at its length even with more bytes after; to the end of the connection; `HEAD`, `204` and `304` with no body; `1xx` skipped.
- [ ] **Lines:** NDJSON pieces cut mid-line and between `\r` and `\n`; `\n`, `\r\n` and `\r` endings; a last line without an end; an empty line is `""`; a line over `limits.body` (`line too long`); invalid UTF-8 (`malformed line`).
- [ ] **SSE:** events split across chunks mid-line and between `\r` and `\n`; `\r`, `\n` and `\r\n` endings; comments; `data` over several lines joined; one space after the colon dropped, a second kept; `event` default `"message"`; `id` carried to later events; `retry` valid and invalid; an event without `data` skipped; a BOM at the start; an unfinished event at the end dropped; an Anthropic-style stream (`message_start`, `content_block_delta` × 3, `ping`, `message_stop`) read in order.
- [ ] **Errors:** a chunk-size line that isn't hex; a body ending inside a chunk; an event larger than `limits.body` (`event too large`); invalid UTF-8 in an event; an idle timeout (the server stops sending; `Err("timed out")` after about `timeout_ms`, and a stream whose server pings every half timeout doesn't time out); `read` after `close` (`stream closed`), after the end (`Ok(None)`); `close` twice.
- [ ] **TLS:** one streamed `https://` response from a local TLS server with a test CA (`tests/tls.rs`'s helpers), through `open_with` and `opts.ca_pem`.
- [ ] **Request side:** `accept-encoding: identity` sent unless the caller set one; `request` unchanged (`tests/http.rs` untouched in behaviour, its helpers moved).

## ACCEPTANCE
- [ ] The OBJECTIVE program, against a local server sending the Anthropic-style stream above slowly, prints the deltas as they arrive.
- [ ] `tests/http_stream.rs`, `tests/http.rs` and `tests/tls.rs` pass; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` are clean.
- [ ] Every `public` item has a `/** … */` comment; the spec (section 6, §11 row 310, the change list), the skill's `std.http` page and CHANGELOG are updated.
