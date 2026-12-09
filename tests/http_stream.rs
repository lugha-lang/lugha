//! `std.http`'s streamed responses end to end: a Lugha client reading
//! bytes, lines and Server-Sent Events from a raw Rust server that writes
//! its reply in pieces, with pauses between them. Loopback only.

#[path = "common/http.rs"]
mod common;

use common::{Case, read_request};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::Stdio;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

/// What the server does next on a connection.
enum Piece {
    Bytes(Vec<u8>),
    Wait(u64),
}

fn bytes(b: &[u8]) -> Piece {
    Piece::Bytes(b.to_vec())
}

/// One `chunked` chunk holding `b`.
fn chunk(b: &[u8]) -> Piece {
    let mut out = format!("{:x}\r\n", b.len()).into_bytes();
    out.extend_from_slice(b);
    out.extend_from_slice(b"\r\n");
    Piece::Bytes(out)
}

const CHUNKED: &[u8] = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
const LAST: &[u8] = b"0\r\n\r\n";

/// Serves one connection per reply, in order: reads its request, then
/// writes the reply's pieces, 20 ms apart, and closes. Gives the requests.
fn serve(replies: Vec<Vec<Piece>>) -> (u16, JoinHandle<Vec<String>>) {
    let raw = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = raw.local_addr().unwrap().port();
    let serving = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for pieces in replies {
            let (mut s, _) = raw.accept().unwrap();
            s.set_nodelay(true).unwrap();
            requests.push(read_request(&mut s));
            for piece in pieces {
                match piece {
                    // The client may have closed already: what it read is what counts.
                    Piece::Bytes(b) => drop(s.write_all(&b).and_then(|_| s.flush())),
                    Piece::Wait(ms) => std::thread::sleep(Duration::from_millis(ms)),
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        requests
    });
    (port, serving)
}

/// Runs `main` (its `PORT` replaced) and gives its output, which must succeed.
fn run(main: &str, port: u16) -> String {
    let case = Case::new(&main.replace("PORT", &port.to_string()));
    let out = case.command().output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn pieces_arrive_before_the_body_ends() {
    let raw = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = raw.local_addr().unwrap().port();
    let (go, wait) = mpsc::channel::<()>();
    let serving = std::thread::spawn(move || {
        let (mut s, _) = raw.accept().unwrap();
        read_request(&mut s);
        s.write_all(CHUNKED).unwrap();
        s.write_all(b"3\r\none\r\n").unwrap();
        // The second piece only once the first has been printed.
        wait.recv_timeout(Duration::from_secs(120)).unwrap();
        s.write_all(b"3\r\ntwo\r\n0\r\n\r\n").unwrap();
    });
    let case = Case::new(
        &r#"import std.http;

fun main(console: Console, net: Net) {
    let mut s = http.open(net, "GET", "http://127.0.0.1:PORT/", Map {}, []).unwrap();
    while let .Ok(.Some(p)) = s.read() {
        console.println(string_from_utf8(p).unwrap());
        console.flush();
    }
    console.println("end");
}
"#
        .replace("PORT", &port.to_string()),
    );
    let mut child = case.command().stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert_eq!(lines.next().unwrap().unwrap(), "one");
    go.send(()).unwrap();
    let rest: Vec<String> = lines.map(|l| l.unwrap()).collect();
    assert_eq!(rest, ["two", "end"]);
    assert!(child.wait().unwrap().success());
    serving.join().unwrap();
}

#[test]
fn every_framing_reads_to_its_end() {
    let (port, serving) = serve(vec![
        vec![bytes(CHUNKED), chunk(b"one"), chunk(b"two"), bytes(LAST)],
        vec![bytes(
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhelloEXTRA",
        )],
        vec![bytes(b"HTTP/1.1 200 OK\r\n\r\nall "), bytes(b"of it")],
        vec![bytes(b"HTTP/1.1 204 No Content\r\n\r\n")],
        vec![bytes(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n")],
        vec![bytes(
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
        )],
        vec![bytes(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")],
    ]);
    let out = run(
        r#"import std.http;

fun main(console: Console, net: Net) {
    let url = "http://127.0.0.1:PORT/";
    let mut a = http.open(net, "GET", url, Map {}, []).unwrap();
    while let .Ok(.Some(p)) = a.read() {
        console.println("piece {string_from_utf8(p).unwrap()}");
    }
    console.println(a.read().debug());
    let mut b = http.open(net, "GET", url, Map {}, []).unwrap();
    console.println(b.text().debug());
    let mut c = http.open(net, "GET", url, Map {}, []).unwrap();
    console.println(c.text().debug());
    let mut d = http.open(net, "GET", url, Map {}, []).unwrap();
    console.println("{d.status} {d.read().debug()}");
    let mut e = http.open(net, "HEAD", url, Map {}, []).unwrap();
    console.println("{e.status} {e.header("Content-Length").debug()} {e.read().debug()}");
    let mut f = http.open(net, "GET", url, Map {}, []).unwrap();
    console.println("{f.status} {f.text().debug()}");
    let mut g = http.open(net, "GET", url, Map { "Accept-Encoding": "gzip" }, []).unwrap();
    g.close();
    console.println(http.open(net, "GET", "ftp://x", Map {}, []).is_err());
}
"#,
        port,
    );
    assert_eq!(
        out,
        "piece one\npiece two\nOk(None)\nOk(\"hello\")\nOk(\"all of it\")\n204 Ok(None)\n\
         200 Some(\"10\") Ok(None)\n200 Ok(\"ok\")\ntrue\n"
    );
    let requests = serving.join().unwrap();
    assert!(
        requests[0].contains("accept-encoding: identity"),
        "{}",
        requests[0]
    );
    assert!(
        requests[6].contains("accept-encoding: gzip"),
        "{}",
        requests[6]
    );
    assert!(!requests[6].contains("identity"), "{}", requests[6]);
}

#[test]
fn lines_end_anywhere_and_are_limited() {
    let (port, serving) = serve(vec![
        vec![
            bytes(CHUNKED),
            chunk(b"{\"a\":1}\n{\"a\""),
            chunk(b":2}\r"),
            chunk(b"\n\r"),
            chunk(b"x\n\nlast"),
            bytes(LAST),
        ],
        vec![bytes(b"HTTP/1.1 200 OK\r\n\r\n0123456789ab\nfine\n")],
        vec![bytes(b"HTTP/1.1 200 OK\r\n\r\n\xff\n")],
    ]);
    let out = run(
        r#"import std.http;
import std.tls;

fun main(console: Console, net: Net) {
    let url = "http://127.0.0.1:PORT/";
    let mut a = http.open(net, "GET", url, Map {}, []).unwrap();
    while let .Ok(.Some(l)) = a.line() {
        console.println("[{l}]");
    }
    console.println(a.line().debug());
    let mut small = http.limits();
    small.body = 8;
    let mut b = http.open_with(net, "GET", url, Map {}, [], small, tls.options()).unwrap();
    console.println(b.line().debug());
    console.println(b.line().debug());
    let mut c = http.open(net, "GET", url, Map {}, []).unwrap();
    console.println(c.line().debug());
}
"#,
        port,
    );
    assert_eq!(
        out,
        "[{\"a\":1}]\n[{\"a\":2}]\n[]\n[x]\n[]\n[last]\nOk(None)\n\
         Err(\"line too long\")\nErr(\"stream closed\")\nErr(\"malformed line\")\n"
    );
    serving.join().unwrap();
}

#[test]
fn events_follow_the_standard() {
    let delta = |t: &str| {
        format!(
            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"delta\":{{\"type\":\"text_delta\",\"text\":\"{t}\"}}}}\n\n"
        )
    };
    let (port, serving) = serve(vec![
        vec![
            bytes(CHUNKED),
            chunk(b"\xef\xbb\xbf: a comment\ndata: one\n\n"),
            chunk(b"event: add\ndata:  two spaces\ndata:x\nid: 7\nret"),
            chunk(b"ry: 300\n\r"),
            chunk(b"\nevent: nodata\n\n"),
            chunk(b"retry: x1\ndata: three\r\r"),
            chunk(b"data: unfinished"),
            bytes(LAST),
        ],
        vec![
            bytes(CHUNKED),
            chunk(b"event: message_start\ndata: {\"type\":\"message_start\"}\n\n"),
            chunk(delta("Hel").as_bytes()),
            chunk(delta("lo").as_bytes()),
            chunk(b"event: ping\ndata: {\"type\": \"ping\"}\n\n"),
            chunk(delta("!").as_bytes()),
            chunk(b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"),
            bytes(LAST),
        ],
    ]);
    let out = run(
        r#"import std.http;
import std.json;

/** The text of a `content_block_delta` event's data. */
fun delta_text(data: string): Option<string> {
    let v = json.parse(data).ok()?;
    json.as_text(json.get(json.get(v, "delta")?, "text")?)
}

fun main(console: Console, net: Net) {
    let url = "http://127.0.0.1:PORT/";
    let mut a = http.open(net, "GET", url, Map {}, []).unwrap();
    while let .Ok(.Some(ev)) = a.event() {
        console.println("{ev.event}|{ev.data.debug()}|{ev.id}|{ev.retry.debug()}");
    }
    console.println(a.event().debug());
    let mut b = http.open(net, "POST", url, Map {}, "{{}}".to_bytes()).unwrap();
    let mut said = "";
    while let .Ok(.Some(ev)) = b.event() {
        if ev.event == "content_block_delta" {
            said = said + delta_text(ev.data).unwrap_or("?");
        } else {
            console.println(ev.event);
        }
    }
    console.println(said);
}
"#,
        port,
    );
    assert_eq!(
        out,
        "message|\"one\"||None\nadd|\" two spaces\\nx\"|7|Some(300)\nmessage|\"three\"|7|None\n\
         Ok(None)\nmessage_start\nping\nmessage_stop\nHello!\n"
    );
    serving.join().unwrap();
}

#[test]
fn failures_close_the_stream() {
    // Pings about 150 ms apart for over 2 s: longer in all than the 1.5 s
    // read timeout below, so only a timeout per read lets the stream live,
    // and each gap a tenth of it, so a slow runner's late sleeps never
    // reach it.
    let mut pings = vec![bytes(CHUNKED)];
    for _ in 0..14 {
        pings.push(chunk(b": ping\n"));
        pings.push(Piece::Wait(130));
    }
    pings.push(chunk(b"data: done\n\n"));
    pings.push(bytes(LAST));
    let (port, serving) = serve(vec![
        vec![bytes(CHUNKED), bytes(b"zz\r\n")],
        vec![bytes(CHUNKED), bytes(b"5\r\nab")],
        vec![
            bytes(CHUNKED),
            chunk(b"data: 0123456789abcdefghij\n\n"),
            bytes(LAST),
        ],
        vec![bytes(CHUNKED), chunk(b"data: \xff\n\n"), bytes(LAST)],
        pings,
        vec![bytes(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")],
        vec![bytes(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")],
        // Last: the server serves one connection at a time, and waits here.
        vec![bytes(CHUNKED), Piece::Wait(4000)],
    ]);
    let out = run(
        r#"import std.http;
import std.tls;

fun drain(console: Console, mut s: http.Stream) {
    loop {
        match s.read() {
            .Ok(.Some(p)) => console.println("piece {p.len}"),
            .Ok(.None) => {
                console.println("end");
                break;
            }
            .Err(e) => {
                console.println("err {e}");
                break;
            }
        }
    }
    console.println(s.read().debug());
}

fun main(console: Console, net: Net) {
    let url = "http://127.0.0.1:PORT/";
    let mut a = http.open(net, "GET", url, Map {}, []).unwrap();
    drain(console, mut a);
    let mut b = http.open(net, "GET", url, Map {}, []).unwrap();
    drain(console, mut b);
    let mut small = http.limits();
    small.body = 16;
    let mut c = http.open_with(net, "GET", url, Map {}, [], small, tls.options()).unwrap();
    console.println(c.event().debug());
    let mut d = http.open(net, "GET", url, Map {}, []).unwrap();
    console.println(d.event().debug());
    let mut quick = http.limits();
    quick.timeout_ms = 1500;
    let mut f = http.open_with(net, "GET", url, Map {}, [], quick, tls.options()).unwrap();
    match f.event() {
        .Ok(.Some(ev)) => console.println(ev.data),
        other => console.println(other.debug()),
    }
    let mut g = http.open(net, "GET", url, Map {}, []).unwrap();
    g.close();
    g.close();
    console.println(g.read().debug());
    let mut h = http.open(net, "GET", url, Map {}, []).unwrap();
    console.println(h.text().debug());
    console.println(h.read().debug());
    console.println(h.line().debug());
    h.close();
    let mut e = http.open_with(net, "GET", url, Map {}, [], quick, tls.options()).unwrap();
    console.println(e.read().debug());
}
"#,
        port,
    );
    assert_eq!(
        out,
        "err malformed response\nErr(\"stream closed\")\n\
         piece 2\nerr malformed response\nErr(\"stream closed\")\n\
         Err(\"event too large\")\nErr(\"malformed event\")\ndone\n\
         Err(\"stream closed\")\nOk(\"ok\")\nOk(None)\nOk(None)\nErr(\"timed out\")\n"
    );
    serving.join().unwrap();
}

#[test]
fn a_streamed_chunk_is_read_however_its_line_ends_arrive() {
    // Each chunk's closing CRLF split, so the client sees a lone CR first.
    let (port, serving) = serve(vec![vec![
        bytes(CHUNKED),
        bytes(b"4\r\nwiki\r"),
        bytes(b"\n5\r\npedia\r"),
        bytes(b"\n"),
        bytes(LAST),
    ]]);
    let out = run(
        r#"import std.http;

fun main(console: Console, net: Net) {
    let mut s = http.open(net, "GET", "http://127.0.0.1:PORT/", Map {}, []).unwrap();
    console.println(s.text().debug());
}
"#,
        port,
    );
    assert_eq!(out, "Ok(\"wikipedia\")\n");
    serving.join().unwrap();
}
