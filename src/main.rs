// Hide the auxiliary console window in release builds (Windows GUI
// subsystem); keep it in debug builds so env_logger output stays visible
// while developing.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod i18n;
mod icons;
#[cfg(target_os = "macos")]
mod macos_window;
mod pty;
mod rendering;
mod shortcuts;
mod terminal;

use anyhow::Result;
use app::GlyphApp;
use pty::PtyHandle;

fn load_icon() -> Option<eframe::egui::viewport::IconData> {
    let bytes = include_bytes!("../assets/logo.png");
    let image = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = image.dimensions();
    Some(eframe::egui::viewport::IconData {
        rgba: image.into_raw(),
        width,
        height,
    })
}

fn shell_quote(value: &str) -> String {
    if value.chars().any(|c| c.is_control()) {
        return String::new();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn is_executable(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn script_shell(path: &std::path::Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "bash" => "/bin/bash",
        "sh" => "/bin/sh",
        "csh" => "/bin/csh",
        "tcsh" => "/bin/tcsh",
        "ksh" => "/bin/ksh",
        "fish" => "fish",
        _ => "/bin/zsh",
    }
}

fn spawn_pty(
    shell: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    script: Option<std::path::PathBuf>,
) -> Result<PtyHandle> {
    let mut pty = PtyHandle::spawn(shell, cwd, cols, rows)?;

    if let Some(script_path) = script {
        let quoted_script = shell_quote(&script_path.to_string_lossy());
        let command = if is_executable(&script_path) {
            format!("{quoted_script}\n")
        } else {
            format!("{} {quoted_script}\n", script_shell(&script_path))
        };
        pty.write(command.as_bytes())?;
    }

    Ok(pty)
}

fn path_string(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

fn canonical_path(path: std::path::PathBuf) -> std::path::PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

fn print_help() {
    use i18n::{tr, Msg};
    println!("Glyph Terminal — {}", tr(Msg::CliTagline));
    println!();
    println!("{}", tr(Msg::CliUsage));
    println!();
    println!("{}", tr(Msg::CliHelpIntro));
    println!("{}", tr(Msg::CliHelpPathLine));
    println!();
    println!("{}", tr(Msg::CliHelpOptions));
    println!("  -V, --version  {}", tr(Msg::CliHelpVersion));
    println!("  -h, --help     {}", tr(Msg::CliHelpHelp));
    println!("      --cwd DIR  {}", tr(Msg::CliHelpCwd));
}

fn main() -> Result<()> {
    env_logger::init();
    i18n::set_language(app::initial_language());

    // Handle CLI flags before spawning any PTY or GUI, so the binary stays
    // scriptable and testable (e.g. `brew test`).
    let mut iter = std::env::args().skip(1);
    let mut cli_cwd: Option<std::path::PathBuf> = None;
    let mut positional: Vec<std::path::PathBuf> = Vec::new();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-V" | "--version" => {
                println!("glyph-terminal {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            "--cwd" => {
                let Some(value) = iter.next() else {
                    eprintln!("{}", i18n::tr(i18n::Msg::CliMissingDir));
                    eprintln!("{}", i18n::tr(i18n::Msg::CliTryHelp));
                    std::process::exit(2);
                };
                cli_cwd = Some(canonical_path(std::path::PathBuf::from(value)));
            }
            "--" => {
                for value in iter {
                    positional.push(canonical_path(std::path::PathBuf::from(value)));
                }
                break;
            }
            other if other.starts_with('-') => {
                eprintln!("{}", i18n::tr_with(i18n::Msg::CliUnknownArg, &[other]));
                eprintln!("{}", i18n::tr(i18n::Msg::CliTryHelp));
                std::process::exit(2);
            }
            other => positional.push(canonical_path(std::path::PathBuf::from(other))),
        }
    }

    let cols: u16 = 120;
    let rows: u16 = 32;

    #[cfg(target_os = "macos")]
    crate::macos_window::set_dock_icon();

    let (configured_shell, configured_cwd) = app::initial_spawn_params();
    let mut cwd = cli_cwd
        .as_ref()
        .map(|path| path_string(path))
        .or(configured_cwd);
    let has_cli_cwd = cli_cwd.is_some();
    let mut script: Option<std::path::PathBuf> = None;

    if let Some(path) = positional.into_iter().next() {
        if path.is_dir() {
            if !has_cli_cwd {
                cwd = Some(path_string(&path));
            }
        } else {
            let parent = path.parent().map(path_string);
            if !has_cli_cwd {
                cwd = parent.or(cwd);
            }
            if path.is_file() {
                script = Some(path);
            }
        }
    } else if let Some(directory) = &cli_cwd {
        if directory.is_dir() {
            cwd = Some(path_string(directory));
        }
    }

    let pty = spawn_pty(configured_shell, cwd, cols, rows, script)?;

    #[cfg(target_os = "macos")]
    crate::macos_window::register_open_urls_handler();

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Glyph Terminal")
        .with_app_id("glyph-terminal")
        .with_inner_size([1100.0, 720.0])
        .with_min_inner_size([500.0, 300.0])
        // Accept OS file drops (e.g. dragging a file into the terminal inserts
        // its path). Required on Windows and harmless on other platforms.
        .with_drag_and_drop(true);

    #[cfg(target_os = "macos")]
    {
        // Native macOS title bar: AppKit draws the real traffic lights and
        // their rounded window corners. The tab bar is extended behind a
        // transparent title bar (like Safari/Xcode), with the title text
        // hidden, so the custom chrome still reaches the top edge.
        viewport = viewport
            .with_decorations(true)
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_titlebar_buttons_shown(true);
    }

    #[cfg(not(target_os = "macos"))]
    {
        // Borderless on Linux/Windows: the UI draws its own window controls.
        viewport = viewport.with_decorations(false);
    }

    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Glyph Terminal",
        options,
        Box::new(move |cc| {
            Ok(Box::new(GlyphApp::new(
                cc,
                pty,
                cols as usize,
                rows as usize,
            )))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))?;

    Ok(())
}
