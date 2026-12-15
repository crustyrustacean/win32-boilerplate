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

use windows::core::{Result, PCWSTR, w};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};


/// An owned WinHTTP handle. WinHttpCloseHandle runs on drop, once.
struct AutoHttp(*mut core::ffi::c_void);

impl Drop for AutoHttp {
    fn drop(&mut self) {
        // SAFETY: the handle came from one of the WinHttp* creators below.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Creates one link of the chain, or fails. [PAIN] #23: the creators
/// return null rather than a Result.
fn checked(handle: *mut core::ffi::c_void, what: &str) -> Result<AutoHttp> {
    if handle.is_null() {
        // The WinHTTP creators set no error the crate exposes; name the link.
        return Err(windows::core::Error::new(
            E_FAIL,
            format!("WinHTTP: {what} failed"),
        ));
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
fn split_url(url: &str) -> Result<Parts> {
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
    let tail = if tail.starts_with('?') { format!("/{tail}") } else { tail };
    let tail = if tail.is_empty() { "/".to_owned() } else { tail };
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
    Ok(Parts { secure, host, port, path: tail })
}

fn bad_url(url: &str) -> windows::core::Error {
    windows::core::Error::new(
        E_INVALIDARG,
        format!("not an http(s) URL: {url}"),
    )
}

/// GETs `url` and returns the body. Blocking: run it on a worker. A
/// non-2xx status is an error carrying the code; a body that is not
/// UTF-8 is an error too, so the app only ever sees text.
pub(super) fn get(url: &str) -> Result<String> {
    let parts = split_url(url)?;
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let host = wide(&parts.host);
    let path = wide(&parts.path);

    // SAFETY: each creator is a plain WinHTTP call; null is checked by
    // `checked`, and every handle is owned by an AutoHttp.
    unsafe {
        let session = checked(
            WinHttpOpen(w!("win32-boilerplate"), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, None, None, 0),
            "open",
        )?;
        let connect = checked(
            WinHttpConnect(session.0, PCWSTR::from_raw(host.as_ptr()), parts.port, 0),
            "connect",
        )?;
        let flags = if parts.secure { WINHTTP_FLAG_SECURE } else { Default::default() };
        let request = checked(
            WinHttpOpenRequest(connect.0, w!("GET"), PCWSTR::from_raw(path.as_ptr()), None, None, std::ptr::null(), flags),
            "open request",
        )?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;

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
        )?;
        let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
        let status: u32 = String::from_utf16_lossy(&buf[..len])
            .trim()
            .parse()
            .map_err(|_| E_FAIL)?;

        // [PAIN] #24: read until nothing is left.
        let mut body = Vec::new();
        loop {
            let mut available = 0u32;
            WinHttpQueryDataAvailable(request.0, &mut available)?;
            if available == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read = 0u32;
            WinHttpReadData(request.0, body.as_mut_ptr().add(start).cast(), available, &mut read)?;
            body.truncate(start + read as usize);
        }
        drop(request);
        drop(connect);
        drop(session);
        if !(200..300).contains(&status) {
            return Err(windows::core::Error::new(
                E_FAIL,
                format!("HTTP {status}"),
            ));
        }
        String::from_utf8(body).map_err(|_| {
            windows::core::Error::new(
                E_FAIL,
                "the body is not UTF-8 text",
            )
        })
    }
}


#[cfg(test)]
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
