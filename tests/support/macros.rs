//! `check!` - the harness's vocabulary. A check that fails says what
//! it expected, at the line that expected it.

#[macro_export]
macro_rules! check {
    ($what:expr, $cond:expr) => {
        if !$cond {
            return $crate::support::fail(concat!($what, " (at ", file!(), ":", line!(), ")"));
        }
    };
    ($what:expr, $cond:expr, $($arg:tt)*) => {
        if !$cond {
            return $crate::support::fail(format!("{}: {} (at {}:{})", $what, format!($($arg)*), file!(), line!()));
        }
    };
}
