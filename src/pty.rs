use anyhow::{Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

/// Windows default shell: PowerShell (the modern Windows default) instead of
/// cmd.exe. Prefers PowerShell 7+ (pwsh.exe) when installed, then the built-in
/// Windows PowerShell, falling back to cmd via COMSPEC.
#[cfg(windows)]
fn default_windows_shell() -> String {
    if let Some(pwsh) = find_in_path("pwsh.exe") {
        return pwsh;
    }
    let system_powershell = std::env::var("SystemRoot")
        .map(|root| {
            std::path::Path::new(&root)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        })
        .ok();
    if let Some(ps) = system_powershell {
        if ps.is_file() {
            return ps.to_string_lossy().into_owned();
        }
    }
    std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".to_string())
}

/// Finds an executable on the current PATH, returning its full path.
#[cfg(windows)]
fn find_in_path(exe: &str) -> Option<String> {
    let path = std::env::var("PATH").ok()?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(exe))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Callback used to wake the UI thread when the PTY produces output.
type WakeCallback = Arc<dyn Fn() + Send + Sync>;

pub struct PtyHandle {
    pub rx: Receiver<Vec<u8>>,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    _child: Box<dyn portable_pty::Child + Send>,
    child_pid: Option<u32>,
    wake: Arc<Mutex<Option<WakeCallback>>>,
}

impl PtyHandle {
    pub fn spawn(shell: Option<String>, cwd: Option<String>, cols: u16, rows: u16) -> Result<Self> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open PTY")?;

        #[cfg(windows)]
        let default_shell = default_windows_shell();
        #[cfg(not(windows))]
        let default_shell = if cfg!(target_os = "macos") {
            // macOS default since Catalina is zsh. When launched from Finder or
            // Dock there is no $SHELL in the environment, so never fall back to
            // bash on macOS.
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string())
        } else {
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string())
        };
        let shell = shell.unwrap_or(default_shell);

        let mut cmd = CommandBuilder::new(&shell);
        #[cfg(target_os = "linux")]
        crate::rendering::restore_pty(&mut cmd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "glyph-terminal");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        if std::env::var_os("LANG").is_none() {
            cmd.env("LANG", "en_US.UTF-8");
        }
        // Inherit common env vars when present
        for key in [
            "HOME",
            "USER",
            "LOGNAME",
            "PATH",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "DBUS_SESSION_BUS_ADDRESS",
            "SSH_AUTH_SOCK",
            "EDITOR",
            "VISUAL",
            "USERPROFILE",
            "SystemRoot",
            "TEMP",
            "TMP",
        ] {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }
        // Windows shells expect a few more system variables that a GUI
        // launch may not forward.
        #[cfg(windows)]
        for key in [
            "COMSPEC",
            "HOMEDRIVE",
            "HOMEPATH",
            "OS",
            "PATHEXT",
            "PROCESSOR_ARCHITECTURE",
            "NUMBER_OF_PROCESSORS",
            "windir",
        ] {
            if let Ok(val) = std::env::var(key) {
                cmd.env(key, val);
            }
        }
        // GUI launches (Dock, Finder, Launchpad) run with a minimal PATH that
        // lacks Homebrew, so commands like `brew` would not exist inside the
        // terminal. Two layers fix it:
        //   1. Seed the common Homebrew prefixes into the inherited PATH.
        //   2. Spawn known shells as login shells (-l) so the user's profile
        //      rebuilds PATH exactly like Terminal.app does.
        #[cfg(target_os = "macos")]
        {
            let path = std::env::var("PATH").unwrap_or_default();
            if !path.contains("/opt/homebrew/bin") && !path.contains("/usr/local/bin") {
                let seeded = format!(
                    "/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/local/sbin:{}",
                    path
                );
                cmd.env("PATH", seeded);
            }
        }
        let basename = if cfg!(windows) {
            String::new()
        } else {
            shell.rsplit('/').next().unwrap_or(&shell).to_lowercase()
        };
        // Unified Glyph prompt: same prompt on every OS. zsh gets it through
        // ZDOTDIR; bash through --rcfile.
        // Login shells are only used on macOS: they are the Terminal.app
        // convention and rebuild PATH (path_helper, Homebrew) on GUI
        // launches. Linux terminals spawn non-login shells (GNOME Terminal,
        // Konsole, xterm...) — replaying /etc/profile there makes distros
        // like Kali print their developer MOTD ("Message from Kali
        // developers") on every new terminal, because their MOTD hook lives
        // in /etc/profile.d and only runs on login shells. The user's config
        // (interactive rc files) is still loaded either way.
        let mut login_shell = cfg!(target_os = "macos") && !basename.is_empty();
        if let Some((dir, style)) = crate::app::shell_integration() {
            match basename.as_str() {
                "zsh" => {
                    cmd.env("ZDOTDIR", &dir);
                }
                "bash" => {
                    cmd.arg("--rcfile");
                    cmd.arg(dir.join("bashrc"));
                    cmd.env("GLYPH_STYLE", &style);
                    login_shell = false; // the rcfile chains the user's profiles
                }
                _ => {}
            }
        }
        if login_shell {
            let login_shells = ["zsh", "bash", "fish", "dash", "sh", "ksh", "tcsh", "csh"];
            if login_shells.contains(&basename.as_str()) {
                cmd.arg("-l");
            }
        }
        let requested_dir = cwd.filter(|p| std::path::Path::new(p).is_dir());
        if let Some(dir) = requested_dir {
            cmd.cwd(dir);
        } else if let Ok(home) = std::env::var("HOME") {
            cmd.cwd(home);
        } else if let Ok(profile) = std::env::var("USERPROFILE") {
            cmd.cwd(profile);
        }
        // Windows: PowerShell does not emit the OSC 7 / OSC 9;9 working
        // directory notifications on its own (Windows Terminal needs the same
        // prompt hook). Inject ours: it chains the user's existing prompt and
        // only reports cwd, enabling "new tab in current directory".
        #[cfg(windows)]
        {
            let shell_basename = std::path::Path::new(&shell)
                .file_name()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let is_powershell = shell_basename == "powershell.exe"
                || shell_basename == "pwsh.exe"
                || shell_basename == "pwsh";
            if is_powershell {
                if let Some(script) = crate::app::ensure_powershell_cwd_integration() {
                    cmd.arg("-NoLogo");
                    cmd.arg("-NoExit");
                    cmd.arg("-ExecutionPolicy");
                    cmd.arg("Bypass");
                    cmd.arg("-Command");
                    // Use PowerShell's escape mechanism to prevent command injection
                    let script_path = script.display().to_string();
                    let escaped = script_path.replace('\'', "`'");
                    cmd.arg(format!(". & '{}'", escaped));
                }
            }
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .context("failed to spawn shell")?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone PTY reader")?;
        let writer = pair
            .master
            .take_writer()
            .context("failed to take PTY writer")?;

        let wake: Arc<Mutex<Option<WakeCallback>>> = Arc::new(Mutex::new(None));
        let wake_reader = Arc::clone(&wake);
        let (tx, rx): (Sender<Vec<u8>>, Receiver<Vec<u8>>) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                        if let Ok(guard) = wake_reader.lock() {
                            if let Some(cb) = guard.as_ref() {
                                cb();
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let child_pid = child.process_id();
        Ok(Self {
            rx,
            writer,
            master: pair.master,
            _child: child,
            child_pid,
            wake,
        })
    }

    pub fn set_wake(&self, cb: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut guard) = self.wake.lock() {
            *guard = Some(Arc::new(cb));
        }
    }

    pub fn write(&mut self, data: &[u8]) -> Result<()> {
        self.writer
            .write_all(data)
            .context("failed to write to PTY")?;
        self.writer.flush().ok();
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        self.resize_pixels(cols, rows, 0, 0)
    }

    pub fn resize_pixels(
        &self,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> Result<()> {
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width,
                pixel_height,
            })
            .context("failed to resize PTY")?;
        Ok(())
    }

    pub fn cwd(&self) -> Option<String> {
        let pid = self.child_pid?;
        // Validate pid is within reasonable range to prevent path traversal
        if pid == 0 || pid > 4_194_304 {
            return None;
        }

        #[cfg(target_os = "linux")]
        {
            let link = std::fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
            return Some(link.to_string_lossy().to_string());
        }

        #[cfg(target_os = "macos")]
        {
            // Fallback: use lsof to resolve cwd
            // Use absolute path to prevent PATH hijacking
            let lsof_cmd = "/usr/sbin/lsof";
            if !std::path::Path::new(lsof_cmd).exists() {
                return None;
            }
            let out = std::process::Command::new(lsof_cmd)
                .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
                .output()
                .ok()?;
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if let Some(path) = line.strip_prefix('n') {
                        if path.starts_with('/') {
                            return Some(path.to_string());
                        }
                    }
                }
            }
            None
        }

        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = pid;
            None
        }
    }
}
