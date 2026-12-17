// build.rs
//
// Embeds the application icon as a resource. Explorer shows the FIRST
// icon in the executable for the file itself, and the window class loads
// the same one for its title bar and taskbar button - so one resource
// serves both, and it must be the only icon (or the lowest-ID one).
//
// `embed-resource` finds rc.exe from the Windows SDK at build time. On a
// machine without the SDK this fails the build with a clear message,
// which is better than shipping an icon-less exe silently.

use embed_resource::{NONE, compile};

fn main() {
    // Re-run when the icon or the script changes.
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=res/app.rc");
    // `manifest_required`, not `manifest_optional`: a Windows build that
    // cannot run rc.exe FAILS here, with the reason. An optional resource
    // would ship an icon-less exe silently, which is the bug this fixes.
    // A build script's only way to fail the build is to exit non-zero, and
    // a panic with the message does exactly that; `expect` is the same
    // thing without the explanation.
    if let Err(reason) = compile("res/app.rc", NONE).manifest_required() {
        panic!(
            "embedding the application icon failed (is the Windows SDK's rc.exe installed?): {reason}"
        );
    }
}
