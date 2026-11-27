use std::fmt;
use std::io;

use crate::security::current_user_sid;

pub const PIPE_PREFIX: &str = r"\\.\pipe\";
const MAX_NAME_BYTES: usize = 256;

/// A validated `\\.\pipe\...` name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipeName(String);

impl PipeName {
    pub fn new(name: impl Into<String>) -> io::Result<Self> {
        let name = name.into();
        let rest = name.strip_prefix(PIPE_PREFIX).unwrap_or_default();
        if rest.is_empty() || rest.contains('\\') || name.len() > MAX_NAME_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{name:?} is not a pipe name of the form \\\\.\\pipe\\<name>"),
            ));
        }
        Ok(Self(name))
    }

    /// `\\.\pipe\local.sluice.<SID>`: one name per Windows user.
    pub fn for_user_sid(sid: &str) -> Self {
        Self(format!("{PIPE_PREFIX}local.sluice.{sid}"))
    }

    pub fn for_current_user() -> io::Result<Self> {
        Ok(Self::for_user_sid(&current_user_sid()?))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PipeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        assert!(PipeName::new(r"\\.\pipe\sluice-test").is_ok());
        assert!(PipeName::new(r"\\.\pipe\").is_err());
        assert!(PipeName::new(r"\\.\pipe\a\b").is_err());
        assert!(PipeName::new("sluice").is_err());
        assert_eq!(
            PipeName::for_user_sid("S-1-5-21-1").as_str(),
            r"\\.\pipe\local.sluice.S-1-5-21-1"
        );
    }

    #[test]
    fn current_user_has_a_pipe_name() {
        let name = PipeName::for_current_user().unwrap();
        assert!(name.as_str().starts_with(r"\\.\pipe\local.sluice.S-1-"));
    }
}
