//! HTTP/1.1 over a Unix socket, by hand: the one request the gate makes
//! (a POST with a JSON body, or a GET) and the one kind of answer it reads
//! (a body sent whole, chunked, or until the server closes), with the
//! server-sent events of a streamed answer split out of it. The workspace
//! has no HTTP crate, and this is all the model's server needs.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};

/// An answer's head, and its body still to be read.
pub struct Response<R: BufRead> {
    pub status: u16,
    pub body: Body<R>,
}

/// Opens the socket and sends one request; the answer's head is read.
pub fn request(socket: &Path, method: &str, path: &str, body: Option<&[u8]>, timeout: Duration) -> Result<Response<BufReader<UnixStream>>> {
    let mut stream = UnixStream::connect(socket).with_context(|| format!("cannot connect to {}", socket.display()))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nAccept: application/json, text/event-stream\r\n");
    if let Some(body) = body {
        head.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if let Some(body) = body {
        stream.write_all(body)?;
    }
    stream.flush()?;
    read_response(BufReader::new(stream))
}

/// The status line and the headers; the body as they say it comes.
pub fn read_response<R: BufRead>(mut reader: R) -> Result<Response<R>> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let version = parts.next().unwrap_or_default();
    if !version.starts_with("HTTP/1.") {
        bail!("not an HTTP answer: {:?}", line.trim());
    }
    let status: u16 = parts.next().and_then(|s| s.parse().ok()).ok_or_else(|| anyhow!("no status in {:?}", line.trim()))?;
    let mut chunked = false;
    let mut length = None;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            bail!("the server closed in the middle of its headers");
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "transfer-encoding" => chunked = value.to_ascii_lowercase().contains("chunked"),
                "content-length" => length = value.parse::<u64>().ok(),
                _ => {}
            }
        }
    }
    let mode = if chunked {
        Mode::Chunked { left: 0, done: false }
    } else if let Some(n) = length {
        Mode::Length(n)
    } else {
        Mode::UntilClose
    };
    Ok(Response { status, body: Body { reader, mode } })
}

enum Mode {
    Chunked { left: u64, done: bool },
    Length(u64),
    UntilClose,
}

/// The body: read as plain bytes whatever way it was sent.
pub struct Body<R: BufRead> {
    reader: R,
    mode: Mode,
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        match &mut self.mode {
            Mode::UntilClose => self.reader.read(buf),
            Mode::Length(left) => {
                if *left == 0 {
                    return Ok(0);
                }
                let want = buf.len().min(*left as usize);
                let n = self.reader.read(&mut buf[..want])?;
                *left -= n as u64;
                Ok(n)
            }
            Mode::Chunked { left, done } => {
                if *done {
                    return Ok(0);
                }
                if *left == 0 {
                    // The size line (a stray empty line before it is passed
                    // over); a chunk's size may carry extensions after a `;`.
                    let mut hex = String::new();
                    for _ in 0..2 {
                        let mut size = String::new();
                        if self.reader.read_line(&mut size)? == 0 {
                            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the server closed before the last chunk"));
                        }
                        hex = size.trim().split(';').next().unwrap_or("").trim().to_string();
                        if !hex.is_empty() {
                            break;
                        }
                    }
                    let n = u64::from_str_radix(&hex, 16).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("bad chunk size {hex:?}")))?;
                    if n == 0 {
                        *done = true;
                        return Ok(0);
                    }
                    *left = n;
                }
                let want = buf.len().min(*left as usize);
                let n = self.reader.read(&mut buf[..want])?;
                if n == 0 {
                    return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the server closed in the middle of a chunk"));
                }
                *left -= n as u64;
                if *left == 0 {
                    // Each chunk ends with CRLF.
                    let mut crlf = [0u8; 2];
                    self.reader.read_exact(&mut crlf)?;
                }
                Ok(n)
            }
        }
    }
}

/// Server-sent events out of a body: each `data:` line's text, until
/// `[DONE]` or the end. Other fields (event:, id:, comments) are passed over.
pub struct Events<R: Read> {
    lines: BufReader<R>,
}

impl<R: Read> Events<R> {
    pub fn new(body: R) -> Self {
        Self { lines: BufReader::new(body) }
    }
}

impl<R: Read> Iterator for Events<R> {
    type Item = Result<String>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut line = String::new();
        loop {
            line.clear();
            match self.lines.read_line(&mut line) {
                Ok(0) => return None,
                Ok(_) => {}
                Err(e) => return Some(Err(e.into())),
            }
            let text = line.trim_end_matches(['\r', '\n']);
            if let Some(data) = text.strip_prefix("data:") {
                let data = data.strip_prefix(' ').unwrap_or(data);
                if data.trim() == "[DONE]" {
                    return None;
                }
                if data.trim().is_empty() {
                    continue;
                }
                return Some(Ok(data.to_string()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body_of(raw: &str) -> (u16, String) {
        let response = read_response(std::io::Cursor::new(raw.as_bytes().to_vec())).unwrap();
        let mut body = response.body;
        let mut text = String::new();
        body.read_to_string(&mut text).unwrap();
        (response.status, text)
    }

    #[test]
    fn a_body_of_a_known_length() {
        let (status, text) = body_of("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello and more");
        assert_eq!(status, 200);
        assert_eq!(text, "hello");
    }

    #[test]
    fn a_chunked_body_with_extensions() {
        let raw = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n6;x=y\r\npedia \r\nE\r\nin \r\n\r\nchunks.\r\n0\r\n\r\n";
        let (_, text) = body_of(raw);
        assert_eq!(text, "Wikipedia in \r\n\r\nchunks.");
    }

    #[test]
    fn a_body_until_the_server_closes() {
        let (status, text) = body_of("HTTP/1.0 503 Service Unavailable\r\nX: y\r\n\r\n{\"error\":1}");
        assert_eq!(status, 503);
        assert_eq!(text, "{\"error\":1}");
    }

    #[test]
    fn not_http_is_an_error() {
        assert!(read_response(std::io::Cursor::new(b"SSH-2.0\r\n".to_vec())).is_err());
    }

    #[test]
    fn events_are_the_data_lines_until_done() {
        let stream = "data: {\"a\":1}\n\n: a comment\nevent: x\ndata:{\"b\":2}\r\n\r\ndata: [DONE]\n\ndata: {\"late\":1}\n";
        let got: Vec<String> = Events::new(stream.as_bytes()).map(|e| e.unwrap()).collect();
        assert_eq!(got, vec!["{\"a\":1}".to_string(), "{\"b\":2}".to_string()]);
    }

    #[test]
    fn events_through_chunks_split_anywhere() {
        // A chunk boundary in the middle of an event's line.
        let raw = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n8\r\ndata: {\"\r\nC\r\nx\":1}\n\ndata: \r\n7\r\n[DONE]\n\r\n0\r\n\r\n";
        let response = read_response(std::io::Cursor::new(raw.as_bytes().to_vec())).unwrap();
        let got: Vec<String> = Events::new(response.body).map(|e| e.unwrap()).collect();
        assert_eq!(got, vec!["{\"x\":1}".to_string()]);
    }
}
