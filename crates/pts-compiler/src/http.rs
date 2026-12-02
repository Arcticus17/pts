use pts_core::PtsError;
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};

/// Pluggable HTTP JSON POST transport (real WinHTTP in production, mock in unit tests).
pub trait HttpTransport {
    fn post_json(
        &self,
        url: &str,
        api_key: Option<&str>,
        body: &str,
        timeout_ms: u64,
    ) -> Result<String, PtsError>;
}

/// Pure-Rust standard Base64 encoder (used for VLM PNG payloads with zero extra crates).
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ParsedUrl {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

pub(crate) fn parse_http_url(url: &str) -> Result<ParsedUrl, PtsError> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(PtsError::InvalidArgument(format!(
            "URL must start with http:// or https://: {url}"
        )));
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(PtsError::InvalidArgument(format!("empty host in URL: {url}")));
    }

    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            let parsed_port = p
                .parse::<u16>()
                .map_err(|_| PtsError::InvalidArgument(format!("invalid port in URL: {url}")))?;
            (h.to_string(), parsed_port)
        }
        _ => (authority.to_string(), if https { 443 } else { 80 }),
    };

    Ok(ParsedUrl {
        https,
        host,
        port,
        path: path.to_string(),
    })
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Native Windows WinHTTP client: zero external TLS crates, supports TLS 1.3 and
/// automatically inherits Windows system proxy settings.
pub struct WinHttpTransport;

impl HttpTransport for WinHttpTransport {
    fn post_json(
        &self,
        url: &str,
        api_key: Option<&str>,
        body: &str,
        timeout_ms: u64,
    ) -> Result<String, PtsError> {
        let parsed = parse_http_url(url)?;
        let agent = to_wide_null("PTS/0.1");
        let host = to_wide_null(&parsed.host);
        let verb = to_wide_null("POST");
        let path = to_wide_null(&parsed.path);

        let mut headers_str = String::from("Content-Type: application/json\r\n");
        if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
            headers_str.push_str(&format!("Authorization: Bearer {}\r\n", key.trim()));
        }
        let headers_wide: Vec<u16> = headers_str.encode_utf16().collect();
        let body_bytes = body.as_bytes();
        let timeout = timeout_ms.min(i32::MAX as u64) as i32;

        unsafe {
            let session = WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
            if session.is_null() {
                return Err(PtsError::CaptureFailed("WinHttpOpen failed".into()));
            }
            let _ = WinHttpSetTimeouts(session, timeout, timeout, timeout, timeout);

            let connect = WinHttpConnect(session, PCWSTR(host.as_ptr()), parsed.port, 0);
            if connect.is_null() {
                let _ = WinHttpCloseHandle(session);
                return Err(PtsError::CaptureFailed(format!(
                    "WinHttpConnect({}:{}) failed",
                    parsed.host, parsed.port
                )));
            }

            let flags = if parsed.https {
                WINHTTP_FLAG_SECURE
            } else {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            };
            let request = WinHttpOpenRequest(
                connect,
                PCWSTR(verb.as_ptr()),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            );
            if request.is_null() {
                let _ = WinHttpCloseHandle(connect);
                let _ = WinHttpCloseHandle(session);
                return Err(PtsError::CaptureFailed("WinHttpOpenRequest failed".into()));
            }

            let send_res = WinHttpSendRequest(
                request,
                Some(&headers_wide),
                Some(body_bytes.as_ptr().cast()),
                body_bytes.len() as u32,
                body_bytes.len() as u32,
                0,
            );
            let recv_res = send_res.and_then(|()| WinHttpReceiveResponse(request, std::ptr::null_mut()));

            let result = match recv_res {
                Err(e) => Err(PtsError::CaptureFailed(format!("WinHTTP request failed: {e}"))),
                Ok(()) => {
                    let mut status_code: u32 = 0;
                    let mut status_len = std::mem::size_of::<u32>() as u32;
                    let _ = WinHttpQueryHeaders(
                        request,
                        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                        PCWSTR::null(),
                        Some((&mut status_code as *mut u32).cast()),
                        &mut status_len,
                        std::ptr::null_mut(),
                    );

                    let mut resp_bytes = Vec::new();
                    loop {
                        let mut avail = 0u32;
                        if WinHttpQueryDataAvailable(request, &mut avail).is_err() || avail == 0 {
                            break;
                        }
                        let mut buf = vec![0u8; avail as usize];
                        let mut read = 0u32;
                        if WinHttpReadData(request, buf.as_mut_ptr().cast(), avail, &mut read).is_err()
                            || read == 0
                        {
                            break;
                        }
                        resp_bytes.extend_from_slice(&buf[..read as usize]);
                    }

                    let text = String::from_utf8_lossy(&resp_bytes).into_owned();
                    if status_code >= 400 {
                        Err(PtsError::CaptureFailed(format!(
                            "HTTP {status_code}: {}",
                            text.chars().take(300).collect::<String>()
                        )))
                    } else {
                        Ok(text)
                    }
                }
            };

            let _ = WinHttpCloseHandle(request);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            result
        }
    }
}
