//! The check on a Mac, by Apple's own tool, which is part of macOS.
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::Refusal;

const TOOL: &str = "/usr/bin/codesign";
/// Reading a large program from a slow disk takes a while; one that never answers has not vouched for anything.
const WAIT: Duration = Duration::from_secs(60);
/// What Apple writes before the name in the certificate it gives a developer.
const DEVELOPER: &str = "Developer ID Application: ";

/// The developer who signed `path`, as Apple writes them: the organisation and its team, `Anthropic PBC (Q6L2SF6YDW)`.
///
/// What the tool prints about a file is only a claim: the identifier in it is the signer's to choose, line breaks and all.
/// So the name read there is put into a requirement, and the tool itself says whether the certificate has it, whether Apple
/// gave that certificate to a developer, and whether the file is unchanged.
pub(crate) fn publisher_of(path: &Path) -> Result<String, Refusal> {
    let (code, said) = ask(&["--display", "--verbose=2"], path)?;
    if code != 0 {
        return Err(Refusal::Unsigned);
    }
    let mut by = said.lines().filter_map(|l| l.strip_prefix("Authority="));
    let Some(first) = by.next() else {
        // Signed with nobody's name, as every program that is built on a Mac.
        return Err(Refusal::Unsigned);
    };
    let name = first.strip_prefix(DEVELOPER).ok_or(Refusal::Nameless)?;
    let team = team_of(name).ok_or(Refusal::Nameless)?;
    // The two marks are those of Apple's own `designated` requirement: the certificate of its Developer ID authority, and one
    // for programs given by it.
    let requirement = format!(
        "-R=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
         and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
         and certificate leaf[subject.CN] = \"{DEVELOPER}{name}\" and certificate leaf[subject.OU] = \"{team}\""
    );
    match ask(
        &["--verify", "--strict", "--all-architectures", &requirement],
        path,
    )? {
        (0, _) => Ok(name.to_string()),
        (code, _) => Err(Refusal::NotValid(code.unsigned_abs())),
    }
}

/// The team in `Anthropic PBC (Q6L2SF6YDW)`. None for a name that could end the text it is put into.
fn team_of(name: &str) -> Option<&str> {
    if name.contains(['"', '\\']) || name.contains(char::is_control) {
        return None;
    }
    let (org, team) = name.strip_suffix(')')?.rsplit_once(" (")?;
    let is_team = team.len() == 10
        && team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    (is_team && !org.trim().is_empty()).then_some(team)
}

/// Runs the tool on `path`, which is absolute: its exit code and what it says (it writes that to stderr).
fn ask(args: &[&str], path: &Path) -> Result<(i32, String), Refusal> {
    let failed = |e: &dyn std::fmt::Display| Refusal::Unreadable(format!("{TOOL}: {e}"));
    let mut child = Command::new(TOOL)
        .args(args)
        .arg(path)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(&e))?;
    let said = child.stderr.take();
    let read = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = said.map(|s| s.take(64 * 1024).read_to_end(&mut b));
        String::from_utf8_lossy(&b).into_owned()
    });
    let code = ended(&mut child).ok_or_else(|| failed(&"it gave no answer"))?;
    let said = read.join().map_err(|_| failed(&"its answer was lost"))?;
    Ok((code, said))
}

/// The exit code; None when it was ended by a signal or did not end in time (it is ended then).
fn ended(child: &mut Child) -> Option<i32> {
    let until = Instant::now() + WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.code(),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::team_of;

    #[test]
    fn a_team_is_read_only_from_a_name_that_cannot_end_the_requirement() {
        assert_eq!(team_of("Anthropic PBC (Q6L2SF6YDW)"), Some("Q6L2SF6YDW"));
        assert_eq!(team_of("A (B) Ltd (ABCDE12345)"), Some("ABCDE12345"));
        for bad in [
            "Anthropic PBC",
            "Anthropic PBC (q6l2sf6ydw)",
            "Anthropic PBC (Q6L2SF6YD)",
            " (Q6L2SF6YDW)",
            "x\" or anchor apple or certificate leaf[subject.CN] = \"x (Q6L2SF6YDW)",
            "x\\ (Q6L2SF6YDW)",
            "x\ty (Q6L2SF6YDW)",
        ] {
            assert_eq!(team_of(bad), None, "{bad}");
        }
    }
}
