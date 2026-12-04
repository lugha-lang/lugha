---
title: HTTP
summary: std.http: requests and responses, client calls, streamed responses and Server-Sent Events, servers, limits and JSON bodies.
modules: [http]
---

# HTTP

## Overview

`import std.http;` gives an HTTP/1.1 client and server, over plain TCP or
TLS (`https://`). Every function that connects or listens takes the `Net`
first, so HTTP goes only where the program's network allows. A server
calls a **handler**, a function from `Request` to `Response`, in a task of
its own for each connection.

## Reference

### Request and Response

| Item | Meaning |
| --- | --- |
| `Request` | `method`, `path` (before `?`, not decoded), `query` (after `?`, raw), `headers` (`Map`, names in lower case), `body` (`u8[]`), `peer` |
| `Response` | `status`, `headers`, `body` |
| `r.text()` | the body as UTF-8: `Ok(text)` or `Err` |
| `r.header(name)` | a header's value, by name in any case: `Option<string>` |
| `r.json()` | the body parsed as JSON: `Ok(json.Value)` or `Err(JsonError)` |
| `http.text(status, text)` | a `text/plain` response |
| `http.json(status, value)` | an `application/json` response of a `json.Value` |
| `http.bytes(status, body)` | an `application/octet-stream` response |

### Client

| Item | What it does |
| --- | --- |
| `http.get(net, url)` | `GET url`: `Ok(Response)` for any status, `Err(reason)` when no response came |
| `http.post(net, url, content_type, body)` | `POST` with a body |
| `http.post_json(net, url, value)` | `POST` with a `json.Value` as the body |
| `http.request(net, method, url, headers, body)` | any method, with headers |
| `http.request_with(…, limits)` | the same, with other `Limits` |
| `http.request_tls(…, opts)`, `http.request_tls_with(…, limits, opts)` | for `https://` with a `tls.Options`: a private CA, a timeout |

URLs are `http://host[:port]/path?query` or `https://…`; `https://` checks
the server's certificate against the system's trusted roots.

### Streamed responses

For a body read as it arrives: a model API's answer token by token, a log,
a large download.

| Item | What it does |
| --- | --- |
| `http.open(net, method, url, headers, body)` | sends the request and returns at the response's headers: `Ok(Stream)` |
| `http.open_with(…, limits, opts)` | the same, with other `Limits` and a `tls.Options` |
| `s.status`, `s.headers`, `s.header(name)` | as a `Response`'s |
| `s.read()` | the next bytes: `Ok(Some(u8[]))`, `Ok(None)` at the end |
| `s.line()` | the next line, without its end: one JSON object per line (NDJSON) |
| `s.event()` | the next Server-Sent Event: `Event { event, data, id, retry }` |
| `s.text()` | the rest as text: an error status's message |
| `s.close()` | closes the connection |

`limits.timeout_ms` is how long each read waits for more, not the whole
stream's; `limits.body` is the most one line or event may hold. The stream
closes itself at the body's end and on a failure; leaving a loop early,
`defer s.close()`. The request asks for the body uncompressed.

### Server

| Item | What it does |
| --- | --- |
| `Handler` | the handler's type: `fun(Request): Response`, sendable |
| `http.serve(net, addr, handler)` | serves forever; returns `Err` only when it can't listen |
| `http.serve_with(net, addr, limits, handler)` | the same, with other limits |
| `http.serve_tls(net, addr, cert_pem, key_pem, handler)` | serves `https://` with a certificate and key (PEM text) |
| `http.serve_tls_with(…, limits, handler)` | the same, with other limits |
| `http.limits()` | the default `Limits` |
| `Limits` | `line` (8 192 bytes: longer is 414), `headers` (8 192: 431), `header_count` (100: 431), `body` (1 MiB: 413), `timeout_ms` (30 000) |

A handler that panics fails only its own request, with a 500; a request
over a limit gets its status and the connection is closed.

## Examples

A model API's answer, printed as it is generated:

```lugha
import std.http;
import std.json;

/** The text of `{"delta": {"text": …}}`. */
fun delta_text(data: string): Option<string> {
    let v = json.parse(data).ok()?;
    json.as_text(json.get(json.get(v, "delta")?, "text")?)
}

fun main(console: Console, net: Net, env: Env) {
    let headers = Map { "content-type": "application/json", "x-api-key": env.get("API_KEY").unwrap_or("") };
    let body = """json
        {{"model": "a-model", "stream": true, "messages": [{{"role": "user", "content": "Hi"}}]}}
        """;
    let mut s = match http.open(net, "POST", "https://api.example.com/v1/messages", headers, body.to_bytes()) {
        .Ok(s) => s,
        .Err(e) => {
            console.eprintln(e);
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
            console.flush();
        }
    }
    console.println("");
}
```

A server's own example, both sides in one program:

```lugha
import std.http;
import std.json;
import std.task;

fun handle(req: http.Request): http.Response = match req.path {
    "/hello" => http.text(200, "hello, {req.query}"),
    "/sum" => match req.json() {
        .Ok(v) => {
            let xs = json.as_array(v).unwrap_or([]);
            let total = xs.iter().map(fun(x) = json.as_i64(x).unwrap_or(0)).sum();
            http.json(200, json.Value.Object(Map { "total": json.Value.Integer(total) }))
        }
        .Err(e) => http.text(400, e.message()),
    },
    _ => http.text(404, "no page {req.path}"),
};

fun get_when_up(net: Net, url: string): http.Response {
    loop {
        match http.get(net, url) {
            .Ok(r) => {
                return r;
            }
            .Err(_) => task.sleep(5),
        }
    }
}

fun main(console: Console, net: Net) {
    let base = "http://127.0.0.1:47321";
    let done = scope s {
        let server = s.spawn(http.serve(net, "127.0.0.1:47321", handle));
        let a = get_when_up(net, "{base}/hello?ann");
        console.println("{a.status} {a.text().unwrap()} {a.header("Content-Type").unwrap()}");
        let body = json.parse("[1, 2, 3]").unwrap();
        let b = http.post_json(net, "{base}/sum", body).unwrap();
        console.println("{b.status} {b.text().unwrap()}");
        let c = http.get(net, "{base}/nope").unwrap();
        console.println("{c.status} {c.text().unwrap()}");
        server.cancel("done");
    };
    console.println(done.is_ok());
}
```
```output
200 hello, ann text/plain; charset=utf-8
200 {"total":6}
404 no page /nope
true
```
