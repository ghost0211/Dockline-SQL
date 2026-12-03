use crate::profiles::SshConfig;
use std::{
    io::{BufRead, BufReader, Read},
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Tunnel {
    child: Mutex<Child>,
    pub local_port: u16,
    recent_stderr: Arc<Mutex<Vec<String>>>,
}

fn format_forward_host(host: &str) -> String {
    let trimmed = host.trim();
    if trimmed.contains(':') && !trimmed.starts_with('[') {
        format!("[{trimmed}]")
    } else {
        trimmed.to_owned()
    }
}

fn validate_ssh_token(value: &str, field: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("SSH {field} is required."));
    }
    if trimmed.starts_with('-') {
        return Err(format!("SSH {field} must not start with '-'."));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(format!("SSH {field} contains invalid characters."));
    }
    Ok(trimmed.to_owned())
}

impl Tunnel {
    pub fn open(config: &SshConfig, target_host: &str, target_port: u16) -> Result<Self, String> {
        let ssh_user = validate_ssh_token(&config.user, "username")?;
        let ssh_host = validate_ssh_token(&config.host, "host")?;
        let fwd_host = validate_ssh_token(target_host, "target host")?;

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
            .arg("-o")
            .arg("LogLevel=ERROR")
            .arg("-p")
            .arg(config.port.to_string())
            .arg("-L")
            .arg(format!(
                "127.0.0.1:{local_port}:{}:{target_port}",
                format_forward_host(&fwd_host)
            ));
        if let Some(key) = &config.identity_file {
            cmd.arg("-i").arg(key);
        }
        cmd.arg("--")
            .arg(format!("{ssh_user}@{ssh_host}"))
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
                let recent_stderr = Arc::new(Mutex::new(Vec::<String>::new()));
                if let Some(stderr) = child.stderr.take() {
                    let sink = Arc::clone(&recent_stderr);
                    thread::spawn(move || {
                        let reader = BufReader::new(stderr);
                        for line in reader.lines().map_while(Result::ok) {
                            if let Ok(mut buf) = sink.lock() {
                                if buf.len() >= 16 {
                                    buf.remove(0);
                                }
                                buf.push(line);
                            }
                        }
                    });
                }
                return Ok(Self {
                    child: Mutex::new(child),
                    local_port,
                    recent_stderr,
                });
            }
            thread::sleep(Duration::from_millis(80));
        }

        let _ = child.kill();
        let _ = child.wait();
        Err("Timed out waiting for the SSH tunnel to open.".into())
    }

    pub fn is_alive(&self) -> bool {
        let Ok(mut guard) = self.child.lock() else {
            return false;
        };
        matches!(guard.try_wait(), Ok(None))
    }

    pub fn last_error(&self) -> Option<String> {
        let guard = self.recent_stderr.lock().ok()?;
        (!guard.is_empty()).then(|| guard.join(" | "))
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ssh_arguments_and_formats_ipv6_forward_host() {
        assert!(validate_ssh_token("-oProxyCommand=calc", "username").is_err());
        assert!(validate_ssh_token(" -bad", "host").is_err());
        assert!(validate_ssh_token("user name", "username").is_err());
        assert_eq!(validate_ssh_token("alice", "username").unwrap(), "alice");
        assert_eq!(format_forward_host("::1"), "[::1]");
        assert_eq!(format_forward_host("[::1]"), "[::1]");
        assert_eq!(format_forward_host("127.0.0.1"), "127.0.0.1");
    }
}
