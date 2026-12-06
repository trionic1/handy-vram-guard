use serde_json::Value;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct CdpTarget {
    pub ws_url: String,
    pub title: String,
    pub url: String,
    pub target_type: String,
}

#[derive(Debug)]
pub enum CdpMessage {
    Response {
        id: u64,
        result: Option<Value>,
        error: Option<Value>,
    },
    BindingCalled {
        name: String,
        payload: String,
    },
    Other(Value),
}

pub fn discover_main_target(port: u16) -> io::Result<Option<CdpTarget>> {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(400))?;
    stream.set_read_timeout(Some(Duration::from_millis(800)))?;
    stream.set_write_timeout(Some(Duration::from_millis(800)))?;

    let req = format!(
        "GET /json HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes())?;

    let mut hdr_buf = Vec::with_capacity(512);
    let mut one = [0u8; 1];
    loop {
        stream.read_exact(&mut one)?;
        hdr_buf.push(one[0]);
        if hdr_buf.ends_with(b"\r\n\r\n") {
            break;
        }
        if hdr_buf.len() > 16384 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "HTTP header too large"));
        }
    }

    let hdr_str = String::from_utf8_lossy(&hdr_buf);
    let mut content_len: Option<usize> = None;
    for line in hdr_str.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse::<usize>().ok();
            }
        }
    }

    let body = if let Some(len) = content_len {
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf)?;
        buf
    } else {
        let mut buf = Vec::new();
        let _ = stream.read_to_end(&mut buf);
        buf
    };

    let arr: Vec<Value> = serde_json::from_slice(&body)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let mut fallback: Option<CdpTarget> = None;
    for item in arr {
        let target_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let url = item.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let ws_url = item
            .get("webSocketDebuggerUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if target_type != "page" || ws_url.is_empty() {
            continue;
        }

        let target = CdpTarget {
            ws_url: ws_url.to_string(),
            title: title.to_string(),
            url: url.to_string(),
            target_type: target_type.to_string(),
        };

        let url_lower = url.to_ascii_lowercase();
        if url_lower.starts_with("http://tauri.localhost") && !url_lower.contains("overlay") {
            return Ok(Some(target));
        }

        if fallback.is_none() && url_lower != "about:blank" && !url_lower.contains("overlay") {
            fallback = Some(target);
        }
    }

    Ok(fallback)
}

pub struct CdpClient {
    stream: TcpStream,
    next_id: u64,
    mask_seed: u32,
}

impl CdpClient {
    pub fn connect(ws_url: &str) -> io::Result<Self> {
        let without_scheme = ws_url
            .strip_prefix("ws://")
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected ws:// url"))?;
        let (host_port, path) = match without_scheme.find('/') {
            Some(idx) => (&without_scheme[..idx], &without_scheme[idx..]),
            None => (without_scheme, "/"),
        };

        let addr: SocketAddr = host_port
            .parse()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;

        let key = "dGhlIHNhbXBsZSBub25jZQ=="; // standard base64 16-byte nonce
        let req = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: {host_port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {key}\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes())?;

        let mut hdr_buf = Vec::with_capacity(512);
        let mut byte = [0u8; 1];
        loop {
            stream.read_exact(&mut byte)?;
            hdr_buf.push(byte[0]);
            if hdr_buf.ends_with(b"\r\n\r\n") {
                break;
            }
            if hdr_buf.len() > 16384 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "handshake header too big"));
            }
        }

        let hdr_str = String::from_utf8_lossy(&hdr_buf);
        if !hdr_str.starts_with("HTTP/1.1 101") {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                format!("unexpected ws handshake: {}", hdr_str.lines().next().unwrap_or("")),
            ));
        }

        stream.set_read_timeout(Some(Duration::from_millis(120)))?;
        Ok(Self {
            stream,
            next_id: 1,
            mask_seed: 0x5A17_C3D1,
        })
    }

    pub fn send_command(&mut self, method: &str, params: Value) -> io::Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = serde_json::json!({
            "id": id,
            "method": method,
            "params": params
        })
        .to_string();
        self.send_frame(0x81, payload.as_bytes())?;
        Ok(id)
    }

    pub fn send_and_wait(&mut self, method: &str, params: Value, timeout: Duration) -> io::Result<Value> {
        let target_id = self.send_command(method, params)?;
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(msg) = self.poll_message()? {
                if let CdpMessage::Response { id, result, error } = msg {
                    if id == target_id {
                        if let Some(err) = error {
                            return Err(io::Error::new(
                                io::ErrorKind::Other,
                                format!("CDP error on {method}: {err}"),
                            ));
                        }
                        return Ok(result.unwrap_or(Value::Null));
                    }
                }
            }
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("timed out waiting for CDP response to {method}"),
        ))
    }

    pub fn poll_message(&mut self) -> io::Result<Option<CdpMessage>> {
        let Some(text) = self.try_read_text_message()? else {
            return Ok(None);
        };
        let val: Value = serde_json::from_str(&text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

        if let Some(id) = val.get("id").and_then(|v| v.as_u64()) {
            return Ok(Some(CdpMessage::Response {
                id,
                result: val.get("result").cloned(),
                error: val.get("error").cloned(),
            }));
        }

        if val.get("method").and_then(|v| v.as_str()) == Some("Runtime.bindingCalled") {
            let params = val.get("params").unwrap_or(&Value::Null);
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let payload = params.get("payload").and_then(|v| v.as_str()).unwrap_or("").to_string();
            return Ok(Some(CdpMessage::BindingCalled { name, payload }));
        }

        Ok(Some(CdpMessage::Other(val)))
    }

    fn send_frame(&mut self, first_byte: u8, payload: &[u8]) -> io::Result<()> {
        let len = payload.len();
        let mut frame = Vec::with_capacity(len + 14);
        frame.push(first_byte);

        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }

        self.mask_seed = self.mask_seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mask = self.mask_seed.to_be_bytes();
        frame.extend_from_slice(&mask);

        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }

        self.stream.write_all(&frame)
    }

    fn try_read_text_message(&mut self) -> io::Result<Option<String>> {
        let mut msg_buf = Vec::new();
        let mut in_fragmented = false;

        loop {
            let mut hdr = [0u8; 2];
            match self.stream.read(&mut hdr[..1]) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "ws closed")),
                Ok(_) => {}
                Err(e) if !in_fragmented && (e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock) => {
                    return Ok(None);
                }
                Err(e) => return Err(e),
            }

            self.read_exact_with_retry(&mut hdr[1..2])?;

            let fin = (hdr[0] & 0x80) != 0;
            let opcode = hdr[0] & 0x0F;
            let masked = (hdr[1] & 0x80) != 0;
            let len_code = hdr[1] & 0x7F;

            let payload_len: usize = match len_code {
                0..=125 => len_code as usize,
                126 => {
                    let mut b = [0u8; 2];
                    self.read_exact_with_retry(&mut b)?;
                    u16::from_be_bytes(b) as usize
                }
                _ => {
                    let mut b = [0u8; 8];
                    self.read_exact_with_retry(&mut b)?;
                    u64::from_be_bytes(b) as usize
                }
            };

            if payload_len > 16 * 1024 * 1024 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "ws frame too large"));
            }

            let mut mask = [0u8; 4];
            if masked {
                self.read_exact_with_retry(&mut mask)?;
            }

            let mut payload = vec![0u8; payload_len];
            if payload_len > 0 {
                self.read_exact_with_retry(&mut payload)?;
            }
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i & 3];
                }
            }

            match opcode {
                0x8 => return Err(io::Error::new(io::ErrorKind::ConnectionReset, "ws close frame")),
                0x9 => {
                    let _ = self.send_frame(0x8A, &payload);
                    if !in_fragmented {
                        return Ok(None);
                    }
                }
                0xA => {
                    if !in_fragmented {
                        return Ok(None);
                    }
                }
                0x1 | 0x2 => {
                    msg_buf.clear();
                    msg_buf.extend_from_slice(&payload);
                    if fin {
                        let s = String::from_utf8(msg_buf)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                        return Ok(Some(s));
                    }
                    in_fragmented = true;
                }
                0x0 => {
                    msg_buf.extend_from_slice(&payload);
                    if fin {
                        let s = String::from_utf8(msg_buf)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                        return Ok(Some(s));
                    }
                }
                _ => {}
            }
        }
    }

    fn read_exact_with_retry(&mut self, mut buf: &mut [u8]) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(4);
        while !buf.is_empty() {
            match self.stream.read(buf) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "ws eof")),
                Ok(n) => {
                    let tmp = buf;
                    buf = &mut tmp[n..];
                }
                Err(e) if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err(e);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}
