//! A strict, bounded HTTP/1.1 request parser and response writer (no chunked encoding, no
//! keep-alive). Everything the parser accepts has an explicit limit.

use std::fmt;

pub const MAX_HEAD: usize = 16 * 1024;
pub const MAX_BODY: usize = 1024 * 1024;
pub const MAX_HEADERS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// Percent-decoded path, e.g. `/api/blocks/sys.core`.
    pub path: String,
    /// Percent-decoded query pairs in order.
    pub query: Vec<(String, String)>,
    /// Header names lower-cased.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// More bytes are needed.
    Incomplete,
    /// Malformed request (400).
    Bad(&'static str),
    /// Head or body over the limits (413 / 431).
    TooLarge(&'static str),
    /// Valid HTTP this server does not support (501), e.g. chunked bodies.
    Unsupported(&'static str),
}

impl ParseError {
    pub fn status(&self) -> u16 {
        match self {
            ParseError::Incomplete | ParseError::Bad(_) => 400,
            ParseError::TooLarge("header section") => 431,
            ParseError::TooLarge(_) => 413,
            ParseError::Unsupported(_) => 501,
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Incomplete => write!(f, "incomplete request"),
            ParseError::Bad(m) => write!(f, "bad request: {m}"),
            ParseError::TooLarge(m) => write!(f, "{m} too large"),
            ParseError::Unsupported(m) => write!(f, "unsupported: {m}"),
        }
    }
}

fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Decode `%XX` escapes (and `+` as space when `plus` is set) into UTF-8.
pub fn percent_decode(s: &str, plus: bool) -> Result<String, ParseError> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = s
                    .get(i + 1..i + 3)
                    .ok_or(ParseError::Bad("truncated percent escape"))?;
                let v = u8::from_str_radix(hex, 16)
                    .map_err(|_| ParseError::Bad("invalid percent escape"))?;
                out.push(v);
                i += 3;
            }
            b'+' if plus => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| ParseError::Bad("escape is not UTF-8"))
}

/// Parse one request from the start of `buf`; returns it and the bytes it used.
pub fn parse_request(buf: &[u8]) -> Result<(Request, usize), ParseError> {
    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err(if buf.len() > MAX_HEAD {
            ParseError::TooLarge("header section")
        } else {
            ParseError::Incomplete
        });
    };
    if end > MAX_HEAD {
        return Err(ParseError::TooLarge("header section"));
    }
    let head =
        std::str::from_utf8(&buf[..end]).map_err(|_| ParseError::Bad("head is not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let line = lines.next().unwrap_or_default();
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ParseError::Bad("request line"));
    };
    if !is_token(method) {
        return Err(ParseError::Bad("method"));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(ParseError::Unsupported("HTTP version"));
    }
    if !target.starts_with('/') {
        return Err(ParseError::Bad("request target must be an absolute path"));
    }
    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    let path = percent_decode(raw_path, false)?;
    let mut query = Vec::new();
    for pair in raw_query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        query.push((percent_decode(k, true)?, percent_decode(v, true)?));
    }

    let mut headers = Vec::new();
    for h in lines {
        if headers.len() == MAX_HEADERS {
            return Err(ParseError::TooLarge("header section"));
        }
        let (name, value) = h.split_once(':').ok_or(ParseError::Bad("header line"))?;
        if !is_token(name) {
            return Err(ParseError::Bad("header name"));
        }
        headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
    }
    if headers.iter().any(|(k, _)| k == "transfer-encoding") {
        return Err(ParseError::Unsupported("transfer-encoding"));
    }
    let mut length = None;
    for (_, v) in headers.iter().filter(|(k, _)| k == "content-length") {
        let n: usize = v.parse().map_err(|_| ParseError::Bad("content-length"))?;
        if length.is_some_and(|l| l != n) {
            return Err(ParseError::Bad("conflicting content-length"));
        }
        length = Some(n);
    }
    let length = length.unwrap_or(0);
    if length > MAX_BODY {
        return Err(ParseError::TooLarge("body"));
    }
    let start = end + 4;
    if buf.len() < start + length {
        return Err(ParseError::Incomplete);
    }
    let req = Request {
        method: method.to_owned(),
        path,
        query,
        headers,
        body: buf[start..start + length].to_vec(),
    };
    Ok((req, start + length))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

/// Sent with every response: no MIME sniffing (ZAP rule 10021), never cached (answers reflect
/// the local Work Space), never framed, no referrer.
pub const SECURITY_HEADERS: &str = "X-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n";

impl Response {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{SECURITY_HEADERS}Connection: close\r\n\r\n",
            self.status,
            reason(self.status),
            self.content_type,
            self.body.len()
        )
        .into_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_request_with_query_and_body() {
        let raw =
            b"POST /api/x%20y?q=a+b&n=%2F HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabcEXTRA";
        let (r, used) = parse_request(raw).unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/api/x y"));
        assert_eq!(r.param("q"), Some("a b"));
        assert_eq!(r.param("n"), Some("/"));
        assert_eq!(r.header("host"), Some("x"));
        assert_eq!((r.body.as_slice(), used), (&b"abc"[..], raw.len() - 5));
    }

    #[test]
    fn rejects_malformed_and_oversized_requests() {
        assert_eq!(
            parse_request(b"GET / HTTP/1.1\r\n"),
            Err(ParseError::Incomplete)
        );
        assert_eq!(
            parse_request(b"GET x HTTP/1.1\r\n\r\n")
                .unwrap_err()
                .status(),
            400
        );
        assert_eq!(
            parse_request(b"GET / HTTP/2\r\n\r\n").unwrap_err().status(),
            501
        );
        assert_eq!(
            parse_request(b"GET / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n")
                .unwrap_err()
                .status(),
            501
        );
        assert_eq!(
            parse_request(b"GET / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab")
                .unwrap_err()
                .status(),
            400
        );
        assert_eq!(
            parse_request(b"GET /%zz HTTP/1.1\r\n\r\n")
                .unwrap_err()
                .status(),
            400
        );
        let big = vec![b'a'; MAX_HEAD + 10];
        assert_eq!(parse_request(&big).unwrap_err().status(), 431);
    }

    #[test]
    fn responses_carry_security_headers() {
        let r = Response {
            status: 200,
            content_type: "application/json",
            body: b"{}".to_vec(),
        };
        let text = String::from_utf8(r.to_bytes()).unwrap();
        assert!(text.contains("\r\nX-Content-Type-Options: nosniff\r\n"));
        assert!(text.contains("\r\nCache-Control: no-store\r\n"));
        assert!(text.ends_with("\r\n\r\n{}"));
    }
}
