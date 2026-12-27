//! What a service's non-JSON answers turn into, against a local server.
use std::io::{Read, Write};
use std::net::TcpListener;

/// Serves `replies` one per connection; the URL, and the requests it saw.
fn serve(replies: Vec<&'static str>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", l.local_addr().unwrap());
    let seen = std::thread::spawn(move || {
        replies
            .into_iter()
            .map(|reply| {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0; 4096];
                let n = s.read(&mut buf).unwrap();
                s.write_all(reply.as_bytes()).unwrap();
                String::from_utf8_lossy(&buf[..n]).to_lowercase()
            })
            .collect()
    });
    (url, seen)
}

async fn ask(replies: Vec<&'static str>) -> (Result<(u16, serde_json::Value), String>, Vec<String>) {
    let (url, seen) = serve(replies);
    let net = pulse_net::http::Net::new().unwrap();
    let r = net.json("YouTube", net.client.get(url)).await.map_err(|e| e.to_string());
    (r, seen.join().unwrap())
}

const OK: &str = "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 7\r\n\r\n{\"a\":1}";
const HTML: &str = "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-type: text/html\r\ncontent-length: 6\r\n\r\n<html>";
const BAD_GZIP: &str = "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-encoding: gzip\r\ncontent-length: 7\r\n\r\n{\"a\":1}";
const CUT: &str = "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 99\r\n\r\n{\"a\"";
const LIMITED: &str = "HTTP/1.1 429 Too Many\r\nconnection: close\r\ncontent-length: 6\r\n\r\n<html>";
const REFUSED: &str = "HTTP/1.1 401 Unauthorized\r\nconnection: close\r\ncontent-length: 0\r\n\r\n";

#[tokio::test]
async fn unreadable_reply_is_asked_for_again_uncompressed() {
    for bad in [HTML, BAD_GZIP, CUT] {
        let (r, seen) = ask(vec![bad, OK]).await;
        assert_eq!(r.unwrap().1["a"], 1);
        assert!(seen[0].contains("accept-encoding: gzip"), "{}", seen[0]);
        assert!(seen[1].contains("accept-encoding: identity"), "{}", seen[1]);
    }
}

#[tokio::test]
async fn still_unreadable_says_what_came_back() {
    let (r, _) = ask(vec![HTML, HTML]).await;
    assert_eq!(r.unwrap_err(), "YouTube sent something unreadable (200, text/html, 6 bytes)");
    let (r, _) = ask(vec![LIMITED, LIMITED]).await;
    assert!(r.unwrap_err().contains("limiting requests"));
    let (r, _) = ask(vec![REFUSED]).await;
    assert_eq!(r.unwrap(), (401, serde_json::Value::Null));
}
