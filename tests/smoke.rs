// The one network test, and it is hand-run: it depends on example.com, so
// it is #[ignore]d out of `cargo test`. Run with:
//
//   cargo test --test smoke -- --ignored --nocapture
//
// The GET itself is the only impure thing in win/http.rs; everything else
// there (URL splitting) is unit-tested headless.

#[test]
#[ignore]
fn a_real_get_reaches_the_network() {
    let body = win32_boilerplate::win::smoke_get("https://example.com/")
        .expect("GET succeeds");
    assert!(body.contains("Example Domain"), "{}", &body[..body.len().min(200)]);
    eprintln!("fetched {} bytes", body.len());
}

#[test]
#[ignore]
fn a_404_is_an_error_naming_the_status() {
    let err = win32_boilerplate::win::smoke_get("https://example.com/does-not-exist-42")
        .expect_err("a 404 is not a success");
    let msg = err.message();
    assert!(msg.contains("HTTP 404"), "{msg}");
    eprintln!("404 -> {msg}");
}
