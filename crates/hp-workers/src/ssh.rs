//! SSH to rented machines with the system's OpenSSH client (ssh, scp): run commands, upload files, and a local
//! port tunnel so the worker protocol travels encrypted and the worker only listens on the machine's loopback.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    /// Private key file.
    pub key: PathBuf,
    /// known_hosts file kept apart from the user's own.
    pub known_hosts: PathBuf,
}

fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

impl Target {
    fn common(&self, cmd: &mut Command) {
        cmd.arg("-i")
            .arg(&self.key)
            .args(["-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=accept-new"])
            .arg("-o")
            .arg(format!("UserKnownHostsFile={}", self.known_hosts.display()))
            .args(["-o", "ConnectTimeout=20", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=4"]);
        no_window(cmd);
    }

    fn dest(&self) -> String {
        format!("{}@{}", self.user, self.host)
    }

    /// Runs `script` with `sh -s` (sent on stdin, so nothing of it shows in process lists) and returns the output.
    pub fn run(&self, script: &str, timeout: Duration) -> Result<String, String> {
        crate::guard::check(crate::guard::Use::Cloud)?;
        let mut cmd = Command::new("ssh");
        self.common(&mut cmd);
        cmd.arg("-p").arg(self.port.to_string()).arg(self.dest()).arg("sh -s");
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("ssh: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(script.as_bytes());
        }
        wait_output(child, timeout, "ssh")
    }

    /// Copies a local file to `remote` (a path on the machine).
    pub fn upload(&self, local: &Path, remote: &str, timeout: Duration) -> Result<(), String> {
        crate::guard::check(crate::guard::Use::Cloud)?;
        let mut cmd = Command::new("scp");
        self.common(&mut cmd);
        cmd.arg("-P").arg(self.port.to_string()).arg(local).arg(format!("{}:{remote}", self.dest()));
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = cmd.spawn().map_err(|e| format!("scp: {e}"))?;
        wait_output(child, timeout, "scp").map(|_| ())
    }

    /// Forwards 127.0.0.1:`local_port` here to 127.0.0.1:`remote_port` on the machine until the tunnel is dropped.
    pub fn tunnel(&self, local_port: u16, remote_port: u16) -> Result<Tunnel, String> {
        crate::guard::check(crate::guard::Use::Cloud)?;
        let mut cmd = Command::new("ssh");
        self.common(&mut cmd);
        cmd.args(["-N", "-o", "ExitOnForwardFailure=yes", "-L"])
            .arg(format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}"))
            .arg("-p")
            .arg(self.port.to_string())
            .arg(self.dest());
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let child = cmd.spawn().map_err(|e| format!("ssh tunnel: {e}"))?;
        Ok(Tunnel { child, local_port })
    }
}

fn wait_output(mut child: Child, timeout: Duration, what: &str) -> Result<String, String> {
    let t0 = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{what}: timed out after {} s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(format!("{what}: {e}")),
        }
    }
    let out = child.wait_with_output().map_err(|e| format!("{what}: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(text)
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let last: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).rev().take(4).collect();
        Err(format!("{what} failed ({}): {}", out.status, last.into_iter().rev().collect::<Vec<_>>().join(" | ")))
    }
}

/// A running `ssh -L` tunnel; killed when dropped.
pub struct Tunnel {
    child: Child,
    pub local_port: u16,
}

impl Tunnel {
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A free local TCP port.
pub fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    l.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}
