use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{IpcError, Request, Response, ServiceStatus};

/// Blocking client (the GUI runs it off the UI thread or with short timeouts).
#[derive(Debug, Clone)]
pub struct IpcClient {
    socket: PathBuf,
    timeout: Duration,
}

impl IpcClient {
    pub fn new(socket: impl AsRef<Path>) -> Self {
        Self {
            socket: socket.as_ref().to_owned(),
            timeout: Duration::from_secs(3),
        }
    }

    /// How long to wait for the service to answer.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn request(&self, req: &Request) -> Result<Response, IpcError> {
        let stream = UnixStream::connect(&self.socket).map_err(IpcError::NotRunning)?;
        stream.set_read_timeout(Some(self.timeout))?;
        stream.set_write_timeout(Some(self.timeout))?;
        let mut line = serde_json::to_string(req)?;
        line.push('\n');
        (&stream).write_all(line.as_bytes())?;
        let mut reader = BufReader::new(&stream);
        let mut buf = String::new();
        reader.read_line(&mut buf)?;
        match serde_json::from_str(&buf)? {
            Response::Error { message } => Err(IpcError::Remote(message)),
            r => Ok(r),
        }
    }

    pub fn status(&self) -> Result<ServiceStatus, IpcError> {
        match self.request(&Request::Status)? {
            Response::Status(s) => Ok(*s),
            _ => Err(IpcError::Unexpected),
        }
    }

    pub fn simple(&self, req: &Request) -> Result<(), IpcError> {
        self.request(req).map(drop)
    }
}
