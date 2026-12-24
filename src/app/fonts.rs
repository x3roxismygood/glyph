//! Font setup: bundled symbol fallbacks plus system font discovery.

use eframe::egui::{FontData, FontDefinitions, FontFamily};

/// Bundled symbol fallback (Noto Sans Symbols 2, SIL OFL 1.1; see
/// `assets/fonts/NotoSansSymbols2-OFL.txt`). It covers the glyphs plain
/// monospace fonts lack and TUIs rely on for spinners and status icons:
/// Braille (U+2800-U+28FF, e.g. OpenCode's default "dots" spinner and its
/// title shimmer), arcs/quadrants (U+25DC-U+25DF, U+25F4-U+25F7), geometric
/// shapes, dingbats and the U+1FB00 octants. Without a fallback covering
/// these, egui renders its replacement box (tofu) instead.
/// Subsetted to terminal symbol ranges and gzipped by
/// `scripts/subset-bundled-fonts.py` (269 KB raw / 115 KB embedded,
/// down from 1.2 MB upstream; retained glyphs are unchanged).
const BUNDLED_SYMBOL_FONT: &[u8] =
    include_bytes!("../../assets/fonts/NotoSansSymbols2-Regular.ttf.gz");

/// Bundled Nerd Font symbols (Symbols Nerd Font Mono; see
/// `assets/fonts/SymbolsNerdFontMono-LICENSE.txt` and
/// `SymbolsNerdFontMono-ATTRIBUTION.txt`). Covers the Private Use Area
/// icon glyphs TUIs such as starship/eza/yazi emit (powerline separators
/// U+E0B0..., Font Awesome, codicons...), which no plain monospace or
/// symbol font provides. Bundled so icons work with no system Nerd Font
/// installed; a system Nerd Font still fills any gaps it has.
/// Subsetted to the BMP (the SMP Material Design set, ~6.9k glyphs, is
/// left to a system Nerd Font) and gzipped by
/// `scripts/subset-bundled-fonts.py` (1.2 MB raw / 795 KB embedded,
/// down from 2.5 MB upstream; retained glyphs are unchanged).
const BUNDLED_NERD_FONT: &[u8] =
    include_bytes!("../../assets/fonts/SymbolsNerdFontMono-Regular.ttf.gz");

/// System fallback fonts larger than this are skipped. egui parses every
/// font in a family at first use and keeps the bytes around, so loading
/// e.g. a 19 MB Noto CJK collection on every start would tax every user
/// for a script most never display; smaller per-script fallbacks (such
/// as Droid Sans Fallback) are still picked up.
const MAX_FALLBACK_FONT_BYTES: u64 = 8 * 1024 * 1024;

/// Filename substrings (compared lowercase, with spaces/`_`/`-` removed) of
/// system fallback fonts, in priority order. The first matching file for
/// each pattern is loaded once. Nerd Font / icon fonts come first because
/// they are the only common source of Private Use Area glyphs (powerline
/// separators, file icons, Font Awesome, ...); broad symbol fonts follow.
const FALLBACK_FONT_PATTERNS: &[&str] = &[
    "symbolsnerdfontmono",
    "symbolsnerdfont",
    "nerdfont",
    // Meslo is the classic Powerline-patched family; its Nerd Font files
    // are named e.g. "MesloLGSNF-Regular" with no "nerd" in the name.
    "meslo",
    "fontawesome",
    "materialdesignicons",
    "powerline",
    "notosanssymbols2",
    "notosanssymbols",
    "freemono",
    "dejavusans",
    "freesans",
    "notosansmath",
    // CJK: the huge multi-face collections are size-guarded out (see
    // MAX_FALLBACK_FONT_BYTES); smaller fallbacks still load.
    "notosanscjk",
    "notoserifcjk",
    "droidsansfallback",
    "symbola",
    "unifont",
    "seguisym",
    "segoeuisymbol",
    "applesymbols",
    "arialunicode",
    "opensymbol",
];

pub(super) fn setup_fonts(ctx: &eframe::egui::Context) {
    ctx.set_fonts(primary_fonts());
}

/// Lowercase a font file name and drop separators so patterns match names
/// like "Segoe UI Symbol.ttf" and "SymbolsNerdFontMono-Regular.ttf" alike.
fn normalize_font_file_name(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '_' | '-'))
        .collect()
}

fn fallback_pattern_matches(normalized_name: &str, pattern: &str) -> bool {
    // DejaVu Sans Mono is a primary-font candidate, not a fallback; the
    // plain (proportional) DejaVu Sans is the one with Braille coverage.
    if pattern == "dejavusans" && normalized_name.contains("dejavusansmono") {
        return false;
    }
    normalized_name.contains(pattern)
}

/// Prefer regular faces over bold/italic/oblique variants of a fallback
/// font, then shorter paths (system truetype dirs over nested copies).
fn fallback_variant_penalty(path: &str) -> (usize, usize) {
    let lower = normalize_font_file_name(path);
    let penalty = if lower.contains("bold") {
        2
    } else if lower.contains("italic") || lower.contains("oblique") {
        1
    } else {
        0
    };
    (penalty, path.len())
}

fn primary_fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut candidates: Vec<String> = Vec::new();

    #[cfg(target_os = "linux")]
    {
        candidates.extend(
            [
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
                "/usr/share/fonts/liberation-mono/LiberationMono-Regular.ttf",
                "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf",
                "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
            ]
            .into_iter()
            .map(|s| s.to_string()),
        );
    }

    #[cfg(target_os = "macos")]
    {
        candidates.extend(
            [
                "/System/Library/Fonts/Menlo.ttc",
                "/System/Library/Fonts/SFNSMono.ttf",
                "/Library/Fonts/Menlo.ttf",
                "/System/Library/Fonts/Supplemental/Menlo.ttc",
            ]
            .into_iter()
            .map(|s| s.to_string()),
        );
    }

    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        for name in ["consola.ttf", "CascadiaMono.ttf", "lucon.ttf", "cour.ttf"] {
            candidates.push(format!("{}\\Fonts\\{}", windir, name));
        }
    }

    // First found monospace becomes the primary font; the rest join the
    // fallback chain so missing glyphs can resolve from other mono fonts.
    let mut inserted_primary = false;
    let mut mono_slot = 0usize;
    for path in &candidates {
        if let Ok(data) = std::fs::read(path) {
            let name = if !inserted_primary {
                inserted_primary = true;
                "mono".to_owned()
            } else {
                mono_slot += 1;
                format!("mono{}", mono_slot)
            };
            fonts.font_data.insert(
                name.clone(),
                std::sync::Arc::new(FontData::from_owned(data)),
            );
            if name == "mono" {
                fonts
                    .families
                    .get_mut(&FontFamily::Monospace)
                    .unwrap()
                    .insert(0, name.clone());
                fonts
                    .families
                    .get_mut(&FontFamily::Proportional)
                    .unwrap()
                    .insert(0, name);
            } else {
                fonts
                    .families
                    .get_mut(&FontFamily::Monospace)
                    .unwrap()
                    .push(name.clone());
                fonts
                    .families
                    .get_mut(&FontFamily::Proportional)
                    .unwrap()
                    .push(name);
            }
        }
    }

    // Symbol fallback fonts so exotic prompt glyphs (kali `㉿`, powerline,
    // nerd icons, Braille spinners, CJK punctuation...) never render as
    // tofu boxes. egui walks each family in order and uses the first font
    // that has the glyph, so append fallbacks after the mono candidates.
    // Order among fallbacks decides whose glyph wins (and its advance
    // width), so it is deliberate:
    //
    // 1. Bundled Nerd Font symbols: monospaced PUA icons (powerline,
    //    Font Awesome...). Before system fonts so the monospaced variant
    //    wins over a proportional Nerd Font's double-width icons.
    insert_bundled_font(&mut fonts, "bundled_nerd_symbols_mono", BUNDLED_NERD_FONT);

    fonts
}

pub(super) fn build_font_definitions() -> FontDefinitions {
    let mut fonts = primary_fonts();
    // 2. System symbol/icon fonts, notably a user-installed Nerd Font for
    //    Private Use Area icons a bundled font lacks, and monospaced
    //    symbol fonts such as FreeMono whose advances match the cell
    //    width exactly. One file per pattern, regular faces first.
    let system_fonts = find_symbol_fonts();
    let mut inserted_paths: Vec<&str> = Vec::new();
    for pattern in FALLBACK_FONT_PATTERNS {
        // The bundled symbol font (step 3) is this pattern's canonical
        // copy; loading a second full one would only duplicate it.
        // (Symbols Nerd Font Mono is *not* skipped: a full system copy
        // fills the SMP Material Design set the bundle omits.)
        if *pattern == "notosanssymbols2" {
            continue;
        }
        let mut candidates: Vec<&String> = system_fonts
            .iter()
            .filter(|path| !inserted_paths.contains(&path.as_str()))
            .filter(|path| {
                let name = std::path::Path::new(path.as_str())
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                fallback_pattern_matches(&normalize_font_file_name(name), pattern)
            })
            .collect();
        if candidates.is_empty() {
            continue;
        }
        candidates.sort_by_key(|path| fallback_variant_penalty(path.as_str()));
        // Size guard: never load a huge collection at startup. Walk the
        // candidates in preference order so an oversized first choice
        // (e.g. a Regular .ttc) does not block a usable smaller face.
        for font_path in candidates {
            if std::fs::metadata(font_path).map(|m| m.len()).unwrap_or(u64::MAX)
                > MAX_FALLBACK_FONT_BYTES
            {
                continue;
            }
            if let Ok(data) = std::fs::read(font_path.as_str()) {
                let name = format!("sym_{pattern}");
                if fonts.font_data.contains_key(&name) {
                    break;
                }
                inserted_paths.push(font_path.as_str());
                fonts.font_data.insert(
                    name.clone(),
                    std::sync::Arc::new(FontData::from_owned(data)),
                );
                fonts
                    .families
                    .get_mut(&FontFamily::Monospace)
                    .unwrap()
                    .push(name.clone());
                fonts
                    .families
                    .get_mut(&FontFamily::Proportional)
                    .unwrap()
                    .push(name);
                break;
            }
        }
    }

    // 3. Bundled symbol font last: always present, even on systems with
    //    no symbol font installed (minimal Linux, stock macOS/Windows),
    //    but behind system fonts so a monospaced face (FreeMono) wins
    //    glyphs like Braille and keeps advances cell-aligned.
    insert_bundled_font(&mut fonts, "bundled_noto_symbols2", BUNDLED_SYMBOL_FONT);

    fonts
}

/// Decompress a gzipped bundled font (see `BUNDLED_*_FONT`). These are
/// fallback-only: on any decompression failure the font is skipped and
/// the remaining fallback chain still applies (the glyph-coverage test
/// in this module guards against a corrupted asset shipping unnoticed).
fn gunzip_font(gzipped: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(gzipped)
        .read_to_end(&mut data)
        .ok()?;
    Some(data)
}

/// Register a gzipped font embedded with `include_bytes!` in both families.
fn insert_bundled_font(fonts: &mut FontDefinitions, name: &str, gzipped: &'static [u8]) {
    let Some(data) = gunzip_font(gzipped) else {
        return;
    };
    fonts.font_data.insert(
        name.to_string(),
        std::sync::Arc::new(FontData::from_owned(data)),
    );
    fonts
        .families
        .get_mut(&FontFamily::Monospace)
        .unwrap()
        .push(name.to_string());
    fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .unwrap()
        .push(name.to_string());
}

/// Font directories searched for system fallback fonts.
fn font_search_roots() -> Vec<std::path::PathBuf> {
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        roots.push(std::path::PathBuf::from(&home).join(".fonts"));
        roots.push(std::path::PathBuf::from(&home).join(".local/share/fonts"));
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg_data_home) = std::env::var("XDG_DATA_HOME") {
            if !xdg_data_home.is_empty() {
                roots.push(std::path::PathBuf::from(xdg_data_home).join("fonts"));
            }
        }
    }
    roots.push(std::path::PathBuf::from("/usr/share/fonts"));
    roots.push(std::path::PathBuf::from("/usr/local/share/fonts"));
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
        roots.push(std::path::PathBuf::from(windir).join("Fonts"));
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            roots.push(
                std::path::PathBuf::from(local_app_data)
                    .join("Microsoft/Windows/Fonts"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        roots.push(std::path::PathBuf::from("/System/Library/Fonts"));
        roots.push(std::path::PathBuf::from("/Library/Fonts"));
        if let Ok(home) = std::env::var("HOME") {
            roots.push(std::path::PathBuf::from(home).join("Library/Fonts"));
        }
    }
    roots
}

/// Best-effort recursive search for system symbol/icon fallback fonts.
///
/// The depth travels with each directory on the stack (a subdirectory is
/// one level deeper than its parent). An earlier version counted *visited*
/// directories instead, so the walk stopped after a handful of unrelated
/// folders and never reached e.g. `truetype/noto/` — no fallback font was
/// ever found and missing glyphs rendered as tofu.
fn find_symbol_fonts() -> Vec<String> {
    find_symbol_fonts_in(&font_search_roots())
}

pub(super) fn find_symbol_fonts_in(roots: &[std::path::PathBuf]) -> Vec<String> {
    const MAX_DEPTH: usize = 4;
    const MAX_DIRS: usize = 4096;
    let mut found: Vec<String> = Vec::new();
    let mut stack: Vec<(std::path::PathBuf, usize)> =
        roots.iter().map(|root| (root.clone(), 0)).collect();
    let mut visited_dirs = 0usize;
    while let Some((dir, depth)) = stack.pop() {
        visited_dirs += 1;
        if visited_dirs > MAX_DIRS {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().map(|t| t.is_dir() || (t.is_symlink() && path.is_dir())).unwrap_or(false) {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lname = name.to_lowercase();
            if !lname.ends_with(".ttf") && !lname.ends_with(".ttc") && !lname.ends_with(".otf") {
                continue;
            }
            // Colour emoji fonts (CBDT bitmaps) cannot be rasterised
            // by egui; including them would only add more tofu boxes.
            if lname.contains("emoji") {
                continue;
            }
            let normalized = normalize_font_file_name(name);
            if FALLBACK_FONT_PATTERNS
                .iter()
                .any(|pattern| fallback_pattern_matches(&normalized, pattern))
            {
                found.push(path.to_string_lossy().to_string());
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::FontId;
    #[test]
    fn find_symbol_fonts_walks_nested_font_dirs() {
        // Regression test: the walk used to stop after a few visited
        // directories, so fonts nested under e.g. `truetype/noto/` were
        // never found and missing glyphs rendered as tofu boxes.
        let root = std::env::temp_dir()
            .join(format!("glyph-font-search-test-{}", std::process::id()));
        let nested = root.join("truetype").join("noto");
        let deep = root.join("a").join("b").join("c");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(nested.join("NotoSansSymbols2-Regular.ttf"), b"").unwrap();
        std::fs::write(deep.join("SymbolsNerdFontMono-Regular.ttf"), b"").unwrap();
        // Nerd Font files whose names carry no "nerd" substring.
        std::fs::write(root.join("MesloLGSNF-Regular.ttf"), b"").unwrap();
        std::fs::write(root.join("PowerlineSymbols.otf"), b"").unwrap();
        std::fs::write(root.join("DroidSansFallbackFull.ttf"), b"").unwrap();
        // The primary monospace font is not a fallback, and colour emoji
        // fonts cannot be rasterised by egui: both must be excluded.
        std::fs::write(root.join("DejaVuSansMono.ttf"), b"").unwrap();
        std::fs::write(root.join("NotoColorEmoji.ttf"), b"").unwrap();

        let found = find_symbol_fonts_in(&[root.clone()]);
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            found.iter().any(|p| p.contains("NotoSansSymbols2")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("SymbolsNerdFontMono")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("MesloLGSNF")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("PowerlineSymbols")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|p| p.contains("DroidSansFallback")),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|p| p.contains("DejaVuSansMono")),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|p| p.contains("Emoji")),
            "{found:?}"
        );
    }
    #[test]
    fn monospace_fallback_covers_tui_spinner_glyphs() {
        // Glyphs TUIs such as OpenCode emit for loading/status states: the
        // "dots" spinner is Braille, alternatives are arcs/quadrants, and
        // newer effects use octants. Plain monospace fonts (DejaVu Sans
        // Mono, Liberation Mono, Noto Sans Mono) have none of the Braille
        // block, so the fallback chain must supply them.
        let definitions = build_font_definitions();
        let mut fonts = eframe::epaint::text::FontsImpl::new(1.0, 1024, definitions);
        let font_id = FontId::monospace(14.0);
        // Braille dots spinner, arcs, quadrants, one U+1FB00 octant.
        let spinners = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏◜◝◞◟◴◵◶◷🬀";
        for c in spinners.chars() {
            assert!(
                fonts.font(&font_id).has_glyph(c),
                "missing glyph {c:?} U+{:04X}",
                c as u32
            );
        }
        // Status markers OpenCode uses for pending/running/completed tools.
        for c in ['●', '▪', '■', '•', '✓', '✗'] {
            assert!(
                fonts.font(&font_id).has_glyph(c),
                "missing glyph {c:?} U+{:04X}",
                c as u32
            );
        }
        // Private Use Area icons from Nerd Font-aware TUIs (powerline
        // separators, home/folder/spinner icons): covered by the bundled
        // Symbols Nerd Font Mono even with no system Nerd Font installed.
        for c in ['\u{E0B0}', '\u{E0B2}', '\u{F015}', '\u{F07B}', '\u{F110}'] {
            assert!(
                fonts.font(&font_id).has_glyph(c),
                "missing PUA glyph U+{:04X}",
                c as u32
            );
        }
        // Common emoji (monochrome presentation via the bundled symbol
        // font and egui's default emoji font).
        for c in ['\u{1F600}', '\u{1F389}', '\u{1F525}', '\u{2764}', '\u{2B50}'] {
            assert!(
                fonts.font(&font_id).has_glyph(c),
                "missing emoji glyph {c:?} U+{:04X}",
                c as u32
            );
        }
    }
}
