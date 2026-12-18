// src/win/http.rs
//
// Sub-system: HTTP. The floor's half of networking: a blocking GET over
// WinHTTP, meant to run on a worker thread (win/bridge.rs), never on the
// UI thread.
//
// Public API, in full:
//
//   get(url) -> Result<Vec<u8>>    the body of a GET, or an error
//
// WinHTTP keeps the dependency count at one (the README's direction #7).
// It is a handle chain, and every link must be closed:
//
//   WinHttpOpen -> WinHttpConnect -> WinHttpOpenRequest -> Send -> Receive
//                                                                     | Read*
//                                                                     v
//                                                       CloseHandle x3 (RAII below)
//
// [PAIN] #23: the chain is asymmetric in the `windows` crate. Open,
// Connect and OpenRequest return a raw *mut c_void - null on failure, no
// Result, no error code; Send, Receive, Read and Close return Result. So
// the first three links are checked by hand, the rest with `?`.
//
// [PAIN] #24: the body arrives in chunks. QueryDataAvailable says how
// many bytes are waiting, ReadData reads them, and the loop ends when
// zero are available. Reading once gets a truncated body and no error.
//
// Why blocking is right HERE: this runs on a worker. On the UI thread a
// blocking GET would freeze the window for the whole round trip - the
// thing the bridge exists to prevent.

use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};
use windows::Win32::System::Diagnostics::Debug::{
    FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

/// An owned WinHTTP handle. WinHttpCloseHandle runs on drop, once.
struct AutoHttp(*mut core::ffi::c_void);

impl Drop for AutoHttp {
    fn drop(&mut self) {
        // SAFETY: the handle came from one of the WinHttp* creators below.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// The most this fetch will read, in bytes. A document in a window, not
/// a download manager.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// Why a GET failed, in the words the user reads. NOT a
/// `windows::core::Error`: whose `Display` appends the HRESULT -
/// "connection failed (0x80004005)" in a dialog box is the floor's
/// plumbing showing through the app's words (\[PAIN] #42]). Each variant
/// IS a sentence; `describe` only has to place it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum HttpError {
    /// Not an http(s) URL.
    BadUrl(String),
    /// A WinHTTP handle could not be created (the link is named).
    WinHttp(String),
    /// A Win32 error from the request itself: connect, send, receive.
    /// Carries the code so the message can say what it was in words.
    Os(u32),
    /// The status line said something other than 2xx.
    Status(u32),
    /// The status line could not be read.
    BadStatus,
    /// 2xx, but the body is not UTF-8 text.
    NotUtf8,
    /// The body went past the cap.
    TooLarge(usize),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpError::BadUrl(u) => write!(f, "not an http(s) URL: {u}"),
            HttpError::WinHttp(what) => write!(f, "{what} failed"),
            // The OS's own words for the code, via `net helpmsg`-style
            // text - or the number if the OS has nothing to say.
            HttpError::Os(code) => match os_message(*code) {
                Some(text) => write!(f, "{text}"),
                None => write!(f, "the connection failed (error {code})"),
            },
            HttpError::Status(s) => write!(f, "HTTP {s}"),
            HttpError::BadStatus => write!(f, "the server's status line was unreadable"),
            HttpError::NotUtf8 => write!(f, "the body is not UTF-8 text"),
            HttpError::TooLarge(cap) => {
                write!(f, "the body is larger than {} MB", cap / (1024 * 1024))
            }
        }
    }
}

/// A WinHTTP call's `windows::core::Error` -> the typed error. The
/// HRESULT's low word is the Win32 code (WinHTTP reports WIN32 errors
/// as 0x8007xxxx); the words come from `os_message`.
fn os_error(e: windows::core::Error) -> HttpError {
    HttpError::Os((e.code().0 & 0xFFFF) as u32)
}

/// The OS's words for a Win32 error code, or None.
fn os_message(code: u32) -> Option<String> {
    let mut buf = [0u16; 512];
    // SAFETY: FormatMessageW writes at most `buf.len()` UTF-16 units into
    // `buf` (the crate's signature takes PWSTR by value, so a stack
    // buffer is the shape it expects) and NUL-terminates.
    let n = unsafe {
        FormatMessageW(
            FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
            None,
            code,
            0,
            PWSTR(buf.as_mut_ptr()),
            buf.len() as u32,
            None,
        )
    };
    if n == 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buf[..n as usize]);
    let text = text.trim().trim_end_matches(['\r', '\n', '.']).to_owned();
    (!text.is_empty()).then_some(text)
}

/// Creates one link of the chain, or fails. [PAIN] #23: the creators
/// return null rather than a Result.
fn checked(handle: *mut core::ffi::c_void, what: &str) -> std::result::Result<AutoHttp, HttpError> {
    if handle.is_null() {
        // The WinHTTP creators set no error the crate exposes; name the link.
        return Err(HttpError::WinHttp(what.to_owned()));
    }
    Ok(AutoHttp(handle))
}

/// A URL taken apart: just enough for a GET.
struct Parts {
    secure: bool,
    host: String,
    port: u16,
    /// The path with its query, starting with '/'. "/" for a bare host.
    path: String,
}

/// Splits an http(s) URL. Pure; tested below.
fn split_url(url: &str) -> std::result::Result<Parts, HttpError> {
    let (scheme, rest) = url.split_once("://").ok_or_else(|| bad_url(url))?;
    let (secure, default_port) = match scheme {
        "https" => (true, 443),
        "http" => (false, 80),
        _ => return Err(bad_url(url)),
    };
    // The authority ends at '/', '?' or '#'.
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    // The tail keeps its query; a bare '?' needs a root path in front.
    let tail: String = rest[end..].chars().take_while(|&c| c != '#').collect();
    let tail = if tail.starts_with('?') {
        format!("/{tail}")
    } else {
        tail
    };
    let tail = if tail.is_empty() {
        "/".to_owned()
    } else {
        tail
    };
    // Host, optionally with :port. No userinfo: not for a starter. A colon
    // that does not introduce a port is a bad URL, not part of the host.
    let (host, port) = match authority.rsplit_once(':') {
        Some((_, p)) if !p.is_empty() => {
            if !p.chars().all(|c| c.is_ascii_digit()) {
                return Err(bad_url(url));
            }
            let port = p.parse().map_err(|_| bad_url(url))?;
            (authority[..authority.len() - p.len() - 1].to_owned(), port)
        }
        Some(_) => return Err(bad_url(url)), // "host:" with nothing after
        None => (authority.to_owned(), default_port),
    };
    if host.is_empty() {
        return Err(bad_url(url));
    }
    Ok(Parts {
        secure,
        host,
        port,
        path: tail,
    })
}

fn bad_url(url: &str) -> HttpError {
    HttpError::BadUrl(url.to_owned())
}

/// GETs `url` and returns the body. Blocking: run it on a worker. A
/// non-2xx status is an error carrying the code; a body that is not
/// UTF-8 is an error too, so the app only ever sees text.
pub(super) fn get(url: &str) -> std::result::Result<String, HttpError> {
    let parts = split_url(url)?;
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let host = wide(&parts.host);
    let path = wide(&parts.path);

    // SAFETY: each creator is a plain WinHTTP call; null is checked by
    // `checked`, and every handle is owned by an AutoHttp.
    unsafe {
        let session = checked(
            WinHttpOpen(
                &HSTRING::from(crate::app::APP_NAME),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                None,
                None,
                0,
            ),
            "open",
        )?;
        // [PAIN] #45: WinHTTP's defaults are long - a minute to resolve,
        // and a receive timeout of "never" in practice for a server that
        // accepts the connection and then says nothing. The worker would
        // sit forever and the status bar would say "fetching..." forever.
        // Ten seconds per phase is generous for a user-facing fetch.
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000).map_err(os_error)?;
        let connect = checked(
            WinHttpConnect(session.0, PCWSTR::from_raw(host.as_ptr()), parts.port, 0),
            "connect",
        )?;
        let flags = if parts.secure {
            WINHTTP_FLAG_SECURE
        } else {
            Default::default()
        };
        let request = checked(
            WinHttpOpenRequest(
                connect.0,
                w!("GET"),
                PCWSTR::from_raw(path.as_ptr()),
                None,
                None,
                std::ptr::null(),
                flags,
            ),
            "open request",
        )?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(os_error)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(os_error)?;

        // A transport success is not a success: 404 is a fine response.
        // [PAIN] #25: the status code comes back as a WIDE STRING, in
        // bytes, with a terminator - and the crate has only the string
        // flag, not the _NUMBER one. Query with an empty buffer to learn
        // the size, query again to fill it, then parse. (Passing a u32
        // here is ERROR_INSUFFICIENT_BUFFER: 0x7a, found the hard way.)
        let mut size = 0u32;
        // SAFETY: out-pointer to an initialized local; request is live.
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE,
            windows::core::PCWSTR::null(),
            None,
            &mut size,
            std::ptr::null_mut(),
        );
        let mut buf = vec![0u16; (size as usize / 2) + 1];
        // SAFETY: `buf` has room for `size` bytes; request is live.
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE,
            windows::core::PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(os_error)?;
        let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
        let status: u32 = String::from_utf16_lossy(&buf[..len])
            .trim()
            .parse()
            .map_err(|_| HttpError::BadStatus)?;

        // [PAIN] #24: read until nothing is left. [PAIN] #45: and stop
        // at a cap - this fetch's whole purpose is to show text in a
        // window, and an unbounded read of a hostile or mistaken URL is
        // an unbounded allocation on the worker.
        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut available).map_err(os_error)?;
            if available == 0 {
                break;
            }
            if body.len() + available as usize > MAX_BODY {
                return Err(HttpError::TooLarge(MAX_BODY));
            }
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                body.as_mut_ptr().add(start).cast(),
                available,
                &mut read,
            )
            .map_err(os_error)?;
            body.truncate(start + read as usize);
        }
        drop(request);
        drop(connect);
        drop(session);
        if !(200..300).contains(&status) {
            return Err(HttpError::Status(status));
        }
        String::from_utf8(body).map_err(|_| HttpError::NotUtf8)
    }
}

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    // Headless: splitting a URL needs no network and no window. The GET
    // itself is not unit-tested - it is the one thing here that is not
    // pure, and a test that depends on example.com is a flaky test.

    use super::*;

    #[test]
    fn a_bare_https_host_is_root_on_443() {
        let p = split_url("https://example.com").unwrap();
        assert!(p.secure);
        assert_eq!(p.host, "example.com");
        assert_eq!(p.port, 443);
        assert_eq!(p.path, "/");
    }

    #[test]
    fn a_path_query_port_and_fragment_are_split() {
        let p = split_url("http://h.test:8080/a/b?x=1&y=2#frag").unwrap();
        assert!(!p.secure);
        assert_eq!(p.host, "h.test");
        assert_eq!(p.port, 8080);
        assert_eq!(p.path, "/a/b?x=1&y=2", "the fragment is dropped");
    }

    #[test]
    fn a_bare_query_becomes_root() {
        let p = split_url("https://h.test?q=1").unwrap();
        assert_eq!(p.path, "/?q=1");
    }

    #[test]
    fn things_that_are_not_http_urls_fail() {
        assert!(split_url("ftp://h.test/").is_err());
        assert!(split_url("example.com").is_err());
        assert!(split_url("https://").is_err());
        assert!(split_url("http://h.test:notaport/").is_err());
    }
}

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod error_tests {
    use super::*;

    // The typed error's whole job: every variant reads as words, and no
    // HRESULT - "(0x80004005)" - can reach a dialog box through it.

    #[test]
    fn every_variant_is_words_without_an_hresult() {
        let all = [
            HttpError::BadUrl("ftp://x".into()),
            HttpError::WinHttp("open".into()),
            HttpError::Os(12029), // ERROR_WINHTTP_CANNOT_CONNECT
            HttpError::Status(404),
            HttpError::BadStatus,
            HttpError::NotUtf8,
            HttpError::TooLarge(8 * 1024 * 1024),
        ];
        for e in all {
            let text = e.to_string();
            assert!(!text.contains("0x"), "{text}");
            assert!(!text.is_empty());
        }
    }

    #[test]
    fn the_words_are_specific() {
        assert_eq!(HttpError::Status(404).to_string(), "HTTP 404");
        assert_eq!(HttpError::NotUtf8.to_string(), "the body is not UTF-8 text");
        assert!(
            HttpError::BadUrl("nope".into())
                .to_string()
                .contains("nope")
        );
        assert_eq!(
            HttpError::TooLarge(8 * 1024 * 1024).to_string(),
            "the body is larger than 8 MB"
        );
    }

    #[test]
    fn the_os_supplies_its_own_words_when_it_has_them() {
        // 5 = ERROR_ACCESS_DENIED: the system has words for it.
        let known = HttpError::Os(5).to_string();
        assert!(
            !known.contains("error 5"),
            "should be the OS's words, got: {known}"
        );
        // 999999: nothing to say, so the number.
        let unknown = HttpError::Os(999_999).to_string();
        assert!(unknown.contains("999999"), "{unknown}");
        // WinHTTP's OWN codes (12002+) live in winhttp.dll's message
        // table, not the system's, so FormatMessageW(FROM_SYSTEM) has no
        // words for them: they take the number form. Still words, still
        // no HRESULT - which is the point of the type.
        let winhttp = HttpError::Os(12029).to_string();
        assert!(
            winhttp.contains("12029") && !winhttp.contains("0x"),
            "{winhttp}"
        );
    }
}
