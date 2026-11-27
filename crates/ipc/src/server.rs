use std::io;

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

use crate::name::PipeName;
use crate::security::{OwnerOnly, current_user_sid};

/// Accepts pipe connections. Always keeps one instance waiting, so a client never finds the
/// name missing while the app runs (which the host would read as "app not running").
#[derive(Debug)]
pub struct PipeServer {
    name: PipeName,
    security: OwnerOnly,
    pending: Option<NamedPipeServer>,
}

impl PipeServer {
    /// Creates the first instance. Fails when any process already owns the name: a second
    /// app, or another process squatting it. Must run inside a tokio runtime.
    pub fn bind(name: PipeName) -> io::Result<PipeServer> {
        let mut security = OwnerOnly::for_sid(&current_user_sid()?)?;
        let first = create(&name, &mut security, true)?;
        Ok(PipeServer {
            name,
            security,
            pending: Some(first),
        })
    }

    pub fn name(&self) -> &PipeName {
        &self.name
    }

    /// Waits for the next client.
    pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
        let server = match self.pending.take() {
            Some(server) => server,
            None => create(&self.name, &mut self.security, false)?,
        };
        server.connect().await?;
        self.pending = create(&self.name, &mut self.security, false).ok();
        Ok(server)
    }
}

fn create(name: &PipeName, security: &mut OwnerOnly, first: bool) -> io::Result<NamedPipeServer> {
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    // SAFETY: `security` points to a valid SECURITY_ATTRIBUTES whose descriptor lives as long
    // as the PipeServer; Windows copies it into the new pipe object.
    unsafe { options.create_with_security_attributes_raw(name.as_str(), security.as_mut_ptr()) }
}
