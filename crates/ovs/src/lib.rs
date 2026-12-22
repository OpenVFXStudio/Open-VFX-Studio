//! The `ovs` binary: the core server, the MCP server and the command line in one executable (port of `packages/cli`).
pub mod cli;
pub mod connect;
mod models_folder;

/// Makes this process's stdin/stdout/stderr handles non-inheritable, like Node's `uv_disable_stdio_inheritance()`
/// at startup (P40). Windows hands every inheritable handle to every child, whatever its stdio settings; without this
/// a detached core started by `ovs new` (or by `ovs mcp`) would hold the caller's pipes open, so the caller would
/// never see EOF. Children that should share our stdio still get it: `Stdio::inherit` passes inheritable duplicates.
/// No-op elsewhere (Unix children only keep fds 0-2, which `Stdio::null` replaces).
pub fn disable_stdio_inheritance() {
    #[cfg(windows)]
    {
        use filedescriptor::{FileDescriptor, StdioDescriptor};
        let dups = [
            (
                StdioDescriptor::Stdin,
                FileDescriptor::dup(&std::io::stdin()),
            ),
            (
                StdioDescriptor::Stdout,
                FileDescriptor::dup(&std::io::stdout()),
            ),
            (
                StdioDescriptor::Stderr,
                FileDescriptor::dup(&std::io::stderr()),
            ),
        ];
        for (which, dup) in dups {
            // `dup` is a non-inheritable copy; redirect_stdio installs a (non-inheritable) copy of it as the std
            // handle and hands back the original, which is closed when dropped.
            if let Ok(d) = dup {
                drop(FileDescriptor::redirect_stdio(&d, which));
            }
        }
    }
}
