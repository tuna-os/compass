//! Keeping text from outside the app out of an option position.
//!
//! A file name, a field of an opened file or a string from another process can
//! begin with `-` or `@`. Given to a program as an argument, that value is read
//! as an option, a list file or a remote archive rather than as data. Every
//! command line in this repository puts such a value after `--` with
//! [`push_after_options`] or [`arg_after_options`], or refuses it.

/// Values a program would read as an option, a list file or a remote archive.
pub const HOSTILE_VALUES: &[&str] = &["-r", "--version", "@list", "-@"];

/// Whether `value` would be read as an option by the program receiving it.
///
/// Absolute paths and URIs start with a path separator or a scheme, so they
/// never match: a leading `-` or `@` is the whole test.
#[must_use]
pub fn is_option_like(value: &str) -> bool {
    value.starts_with('-') || value.starts_with('@')
}

/// Appends an outside value to `args` where it cannot be read as an option.
///
/// An option-like value is preceded by `--`; a path or URI is appended as it
/// is. Call this for the last, positional arguments of a command: everything
/// after `--` is data.
pub fn push_after_options(args: &mut Vec<String>, value: &str) {
    if is_option_like(value) {
        args.push("--".to_owned());
    }
    args.push(value.to_owned());
}

/// Adds an outside value to `command` where it cannot be read as an option.
///
/// The `Command` form of [`push_after_options`], for command lines that are
/// built directly as a process rather than as an argument vector.
pub fn arg_after_options(command: &mut std::process::Command, value: &str) {
    if is_option_like(value) {
        command.arg("--");
    }
    command.arg(value);
}

#[cfg(test)]
mod tests {
    use super::{HOSTILE_VALUES, arg_after_options, is_option_like, push_after_options};

    #[test]
    fn a_leading_dash_or_at_is_not_an_option() {
        for value in HOSTILE_VALUES {
            assert!(is_option_like(value));

            let mut args = vec!["before".to_owned()];
            push_after_options(&mut args, value);
            assert_eq!(
                args,
                vec!["before".to_owned(), "--".to_owned(), (*value).to_owned()]
            );

            let mut command = std::process::Command::new("program");
            arg_after_options(&mut command, value);
            let actual: Vec<_> = command
                .get_args()
                .map(|arg| arg.to_string_lossy())
                .collect();
            assert_eq!(actual[0].as_ref(), "--");
            assert_eq!(actual[1].as_ref(), *value);
        }
    }

    #[test]
    fn an_absolute_path_or_uri_needs_no_separator() {
        for value in ["/tmp/-r", "file:///tmp/@list"] {
            assert!(!is_option_like(value));

            let mut args = vec!["before".to_owned()];
            push_after_options(&mut args, value);
            assert_eq!(args, vec!["before".to_owned(), (*value).to_owned()]);
        }
    }
}
