//! Small, shared process-launch adapters for desktop runtimes.
//!
//! Windows npm installations expose many CLIs as `.cmd` shims. `CreateProcess`
//! cannot execute those scripts directly, so they need the same `cmd.exe`
//! trampoline a normal Windows terminal uses. Native executables stay direct;
//! the wrapper is only for the two script extensions we explicitly support.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Start background CLI processes without creating a visible console window
/// when FlagForge AI is built as a Windows GUI application. Interactive sessions
/// use ConPTY separately and keep their output in the app's terminal pane.
#[allow(unused_mut)] // Windows needs mut for creation_flags; other platforms do not.
pub(crate) fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcessInvocation {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

/// Returns the real program and argument vector for a child process.
///
/// The Windows branch deliberately keeps the script path and every argument
/// as separate argv entries. That lets the platform's command-line quoting
/// handle spaces and avoids assembling a user-controlled command string.
pub(crate) fn invocation(program: &Path, args: &[String]) -> ProcessInvocation {
    #[cfg(windows)]
    if is_windows_script(program) {
        return ProcessInvocation {
            program: command_shell(),
            args: windows_script_arguments(program, args),
        };
    }

    ProcessInvocation {
        program: program.to_path_buf(),
        args: args.iter().map(OsString::from).collect(),
    }
}

/// The fixed argv prefix used to execute a Windows command shim.
///
/// This is kept platform-independent so it can be regression-tested on the
/// development host even when the test runner itself is macOS.
#[cfg(any(windows, test))]
pub(crate) fn windows_script_arguments(program: &Path, args: &[String]) -> Vec<OsString> {
    let mut invocation = vec![
        OsString::from("/D"),
        OsString::from("/S"),
        OsString::from("/C"),
        OsString::from("call"),
        program.as_os_str().to_os_string(),
    ];
    invocation.extend(args.iter().map(OsString::from));
    invocation
}

#[cfg(windows)]
fn is_windows_script(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
        })
}

#[cfg(windows)]
fn command_shell() -> PathBuf {
    std::env::var_os("ComSpec")
        .or_else(|| std::env::var_os("COMSPEC"))
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("cmd.exe"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn windows_script_invocation_keeps_the_script_and_arguments_separate() {
        let args = super::windows_script_arguments(
            Path::new(r"C:\Users\Monish\AppData\Roaming\npm\claude.cmd"),
            &["--permission-mode".to_string(), "auto".to_string()],
        );

        assert_eq!(
            args,
            vec![
                std::ffi::OsString::from("/D"),
                std::ffi::OsString::from("/S"),
                std::ffi::OsString::from("/C"),
                std::ffi::OsString::from("call"),
                std::ffi::OsString::from(r"C:\Users\Monish\AppData\Roaming\npm\claude.cmd"),
                std::ffi::OsString::from("--permission-mode"),
                std::ffi::OsString::from("auto"),
            ]
        );
    }
}
