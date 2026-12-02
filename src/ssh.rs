use crate::profiles::SshConfig;
use std::{
    io::Read,
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Tunnel {
    child: Child,
    pub local_port: u16,
}

impl Tunnel {
    pub fn open(config: &SshConfig, target_host: &str, target_port: u16) -> Result<Self, String> {
        if config.host.trim().is_empty() || config.user.trim().is_empty() {
            return Err("SSH host and username are required.".into());
        }
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|err| format!("Could not allocate local tunnel port: {err}"))?;
        let local_port = listener
            .local_addr()
            .map_err(|err| format!("Could not read local tunnel port: {err}"))?
            .port();
        drop(listener);

        let mut cmd = Command::new("ssh");
        cmd.arg("-N")
            .arg("-o")
            .arg("ExitOnForwardFailure=yes")
            .arg("-o")
            .arg("BatchMode=yes")
            .arg("-o")
            .arg("ServerAliveInterval=30")
            .arg("-o")
            .arg("ServerAliveCountMax=3")
            .arg("-o")
            .arg("ConnectTimeout=8")
            .arg("-p")
            .arg(config.port.to_string())
            .arg("-L")
            .arg(format!(
                "127.0.0.1:{local_port}:{target_host}:{target_port}"
            ));
        if let Some(key) = &config.identity_file {
            cmd.arg("-i").arg(key);
        }
        cmd.arg(format!("{}@{}", config.user.trim(), config.host.trim()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|err| format!("Could not launch ssh for tunnel: {err}"))?;

        let addr: SocketAddr = format!("127.0.0.1:{local_port}").parse().unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Some(status) = child
                .try_wait()
                .map_err(|err| format!("SSH tunnel process error: {err}"))?
            {
                let mut detail = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    let _ = stderr.read_to_string(&mut detail);
                }
                let detail = detail.trim();
                return Err(if detail.is_empty() {
                    format!("SSH tunnel exited early ({status}).")
                } else {
                    format!("SSH tunnel failed: {detail}")
                });
            }
            if TcpStream::connect_timeout(&addr, Duration::from_millis(120)).is_ok() {
                return Ok(Self { child, local_port });
            }
            thread::sleep(Duration::from_millis(80));
        }

        let _ = child.kill();
        let _ = child.wait();
        Err("Timed out waiting for the SSH tunnel to open.".into())
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
