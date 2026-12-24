//! Minimal UI localization: a global `Language` plus a compile-checked
//! string table.
//!
//! `tr(Msg)` returns the string for the active language; formatted strings
//! keep a `{}` placeholder and go through `tr_with`. The tables are two
//! exhaustive `match`es, so adding a `Msg` variant without translating it
//! fails to compile. No external i18n crates: ~170 strings don't justify one.

use std::sync::atomic::{AtomicU8, Ordering};

/// Interface language. `Es` is the default (the project's origin).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Es,
    En,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::Es, Language::En];

    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "en" => Language::En,
            _ => Language::Es,
        }
    }

    /// Stable config-file identifier.
    pub fn id(self) -> &'static str {
        match self {
            Language::Es => "es",
            Language::En => "en",
        }
    }

    /// Endonym shown in the language picker.
    pub fn label(self) -> &'static str {
        match self {
            Language::Es => "Español",
            Language::En => "English",
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0); // 0 = Es, 1 = En

pub fn set_language(lang: Language) {
    LANG.store(lang as u8, Ordering::Relaxed);
}

pub fn language() -> Language {
    match LANG.load(Ordering::Relaxed) {
        1 => Language::En,
        _ => Language::Es,
    }
}

/// One variant per translatable UI string.
///
/// `allow(dead_code)`: a few strings are only referenced behind platform
/// `#[cfg]`s (e.g. the integrated window controls are Linux/Windows-only),
/// so on the remaining platforms those variants are legitimately unused.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    // Tabs, panes and windows
    TabClosed,
    PaneClosed,
    PaneProcessExited,
    PaneSplitCols,
    PaneSplitRows,
    SplitFailed,
    NewTabCreated,
    NewTabFailed,
    CloseTerminalHover,
    CloseTabHover,
    NewTabHover,
    SettingsHover,
    MenuRenameTab,
    MenuSplitSide,
    MenuSplitTopBottom,
    MenuRemoveColor,
    MenuCloseTab,
    MenuClosePane,
    TabColorRemoved,
    MenuCopy,
    MenuPaste,
    MenuSelectAll,
    MenuClearSelection,
    MenuClear,
    NothingToCopy,
    Copied,
    PasteFailed,
    Pasted,
    ClipboardReadFailed,
    ClipboardReadFailedHint,
    OpeningUrl,
    DropNotAFile,
    PathInserted,
    PathsInserted,
    DropHintPlural,
    DropHintOne,
    WindowMinimize,
    WindowMaximizeRestore,
    WindowClose,
    CloseWithEsc,

    // Rename / split modals
    RenameModalTitle,
    RenameModalNameHint,
    RenameModalNameExample,
    TabColorTitle,
    TabColorHint,
    ApplyButton,
    NoColor,
    SaveButton,
    UsePathButton,
    CancelButton,
    TabRenamed,
    NameResetToPath,
    InvalidColor,
    SplitModalTitle,
    SplitModalDesc,
    SplitSideBySideButton,
    SplitVerticalHint,
    SplitTopBottomButton,
    SplitHorizontalHint,
    SplitDragHint,

    // Action toasts
    ThemeApplied,
    ShortcutUpdated,
    ShortcutResetOne,
    ShortcutsResetAll,
    ShortcutInUse,
    ShortcutNeedsModifier,
    UnifiedPromptOn,
    UnifiedPromptOff,
    StartupDirUserHome,
    StartupDirUpdated,
    StartupDirInvalid,
    ShellSystemDefault,
    ShellUpdated,
    ShellNotFound,
    LanguageChangedTo,

    // Shortcut labels (settings + help)
    ShortcutNewTab,
    ShortcutCloseTab,
    ShortcutNextTab,
    ShortcutPrevTab,
    ShortcutRenameTab,
    ShortcutSplitVertical,
    ShortcutSplitHorizontal,
    ShortcutSplitMenu,
    ShortcutClosePane,
    ShortcutCloseWindow,
    ShortcutFocusLeft,
    ShortcutFocusRight,
    ShortcutFocusUp,
    ShortcutFocusDown,
    ShortcutResizeLeft,
    ShortcutResizeRight,
    ShortcutResizeUp,
    ShortcutResizeDown,
    ShortcutOpenSettings,
    ShortcutZoomIn,
    ShortcutZoomOut,
    ShortcutZoomReset,

    // Settings nav and pages
    NavThemes,
    NavAppearance,
    NavGeneral,
    NavShortcuts,
    NavHelp,
    SettingsTitle,
    CloseButton,
    ThemesPageTitle,
    ThemesPageDesc,
    ThemeButtonApply,
    ThemeButtonActive,
    AppearancePageTitle,
    AppearancePageDesc,
    FontSectionTitle,
    ResetButton,
    CursorSectionTitle,
    CursorSectionDesc,
    PromptSectionTitle,
    PromptSectionDesc,
    UnifiedPromptCheckbox,
    StyleLabel,
    PreviewLabel,
    LanguageSectionTitle,
    LanguageSectionDesc,
    GeneralPageTitle,
    GeneralPageDesc,
    StartupDirSection,
    StartupDirDesc,
    InheritTabDirectory,
    PathLabel,
    PathExampleWin,
    PathExampleUnix,
    ShellSection,
    ShellDesc,
    ShellExampleWin,
    ShellExampleUnix,
    SelectionSectionTitle,
    CommandHistoryTitle,
    CommandHistoryToggle,
    CommandHistoryHint,
    RenderTitle,
    RenderAuto,
    RenderHardware,
    RenderSoftware,
    RenderAutoHint,
    RenderHwHint,
    RenderSwHint,
    RenderRestart,
    CopyOnSelectCheckbox,
    ScrollbackSection,
    ScrollbackDesc,
    ScrollbackCurrent,

    // Shortcuts page
    ShortcutsPageTitle,
    ShortcutsPageDesc,
    RecordingHint,
    RecordingPlaceholder,
    ResetShortcutHover,
    ResetAllShortcutsButton,
    ShortcutsFixedNote,
    GroupTabs,
    GroupPaneSplitting,
    GroupPaneFocus,
    GroupPaneResize,
    GroupApp,

    // Help page
    HelpPageTitle,
    HelpPageDesc,
    HelpKeyboardSection,
    HelpSwitchTabs,
    HelpGoToTab,
    HelpMoveBetweenPanes,
    HelpMoveDividers,
    HelpAcceptSuggestion,
    HelpCommandHistory,
    HelpCopyPaste,
    HelpContinuousZoom,
    HelpMouseSection,
    HelpMouseDrag,
    HelpMouseDragDesc,
    HelpMouseWord,
    HelpMouseWordDesc,
    HelpMouseTriple,
    HelpMouseTripleDesc,
    HelpMouseUrl,
    HelpMouseUrlDesc,
    HelpMousePaneMenu,
    HelpMousePaneMenuDesc,
    HelpMouseTabDouble,
    HelpMouseTabDoubleDesc,
    HelpMouseTabMenu,
    HelpMouseTabMenuDesc,
    HelpMouseBarDouble,
    HelpMouseBarDoubleDesc,
    HelpMouseScroll,
    HelpMouseScrollDesc,
    HelpMouseZoom,
    HelpMouseZoomDesc,
    HelpSuggestionsSection,
    HelpSuggestionsBody,
    HelpSuggestionsAccept,
    HelpCustomSection,
    HelpCustomThemes,
    HelpCustomFont,
    HelpCustomTabs,
    HelpCustomScrollback,
    HelpAuthorSection,
    HelpAuthorBody,

    // Tab titles
    NewTabTitle,

    // Theme descriptions
    ThemeDescDark,
    ThemeDescTokyoNight,
    ThemeDescCatppuccin,
    ThemeDescDracula,
    ThemeDescGruvbox,
    ThemeDescOneDark,
    ThemeDescRosePine,
    ThemeDescEverforest,
    ThemeDescKanagawa,
    ThemeDescNord,
    ThemeDescMonokai,
    ThemeDescCyberpunk,
    ThemeDescSolarizedDark,
    ThemeDescLight,
    ThemeDescSolarizedLight,
    ThemeDescCustom,

    // Style labels
    StyleArrow,
    StyleBlock,
    StyleGlyphBoxes,
    WordBlock,
    WordBar,
    WordUnderline,

    // Native macOS menu bar
    MenuAbout,
    MenuSettings,
    MenuServices,
    MenuHideApp,
    MenuHideOthers,
    MenuShowAll,
    MenuQuit,
    MenuWindow,
    MenuFullscreen,

    // CLI
    CliTagline,
    CliUsage,
    CliHelpIntro,
    CliHelpPathLine,
    CliHelpOptions,
    CliHelpVersion,
    CliHelpHelp,
    CliHelpCwd,
    CliMissingDir,
    CliTryHelp,
    CliUnknownArg,
}

/// Translate `key` for the active language.
pub fn tr(key: Msg) -> &'static str {
    match language() {
        Language::En => en(key),
        Language::Es => es(key),
    }
}

/// Translate `key` and substitute its `{}` placeholders with `args`, in order.
pub fn tr_with(key: Msg, args: &[&str]) -> String {
    let mut out = tr(key).to_string();
    for arg in args {
        if let Some(i) = out.find("{}") {
            out.replace_range(i..i + 2, arg);
        }
    }
    out
}

fn es(key: Msg) -> &'static str {
    match key {
        // Tabs, panes and windows
        Msg::TabClosed => "Pestaña cerrada",
        Msg::PaneClosed => "Panel cerrado",
        Msg::PaneProcessExited => "Un proceso de pestaña/panel terminó",
        Msg::PaneSplitCols => "Panel dividido (columnas)",
        Msg::PaneSplitRows => "Panel dividido (filas)",
        Msg::SplitFailed => "No se pudo dividir: {}",
        Msg::NewTabCreated => "Nueva pestaña {}",
        Msg::NewTabFailed => "No se pudo crear pestaña: {}",
        Msg::CloseTerminalHover => "Cerrar terminal",
        Msg::CloseTabHover => "Cerrar pestaña",
        Msg::NewTabHover => "Nueva pestaña ({})",
        Msg::SettingsHover => "Ajustes ({})",
        Msg::MenuRenameTab => "Renombrar pestaña",
        Msg::MenuSplitSide => "Dividir lado a lado",
        Msg::MenuSplitTopBottom => "Dividir arriba y abajo",
        Msg::MenuRemoveColor => "Quitar color",
        Msg::MenuCloseTab => "Cerrar pestaña",
        Msg::MenuClosePane => "Cerrar panel",
        Msg::TabColorRemoved => "Color de pestaña quitado",
        Msg::MenuCopy => "Copiar        (Ctrl+Shift+C)",
        Msg::MenuPaste => "Pegar         (Ctrl+Shift+V)",
        Msg::MenuSelectAll => "Seleccionar todo",
        Msg::MenuClearSelection => "Limpiar selección",
        Msg::MenuClear => "Limpiar",
        Msg::NothingToCopy => "Nada seleccionado para copiar",
        Msg::Copied => "Contenido copiado",
        Msg::PasteFailed => "No se pudo pegar",
        Msg::Pasted => "Texto pegado",
        Msg::ClipboardReadFailed => "No se pudo leer el portapapeles",
        Msg::ClipboardReadFailedHint => "No se pudo leer el portapapeles (usa Ctrl+Shift+V)",
        Msg::OpeningUrl => "Abriendo {}",
        Msg::DropNotAFile => "El elemento arrastrado no es un archivo",
        Msg::PathInserted => "Ruta insertada",
        Msg::PathsInserted => "{} rutas insertadas",
        Msg::DropHintPlural => "Suelta para insertar {} rutas",
        Msg::DropHintOne => "Suelta para insertar la ruta",
        Msg::WindowMinimize => "Minimizar",
        Msg::WindowMaximizeRestore => "Maximizar / Restaurar",
        Msg::WindowClose => "Cerrar",
        Msg::CloseWithEsc => "Cerrar (Esc)",

        // Rename / split modals
        Msg::RenameModalTitle => "Renombrar pestaña",
        Msg::RenameModalNameHint => "Nombre visible para esta pestaña",
        Msg::RenameModalNameExample => "Ej: frontend, logs, ssh",
        Msg::TabColorTitle => "Color de pestaña",
        Msg::TabColorHint => "Elige un color para esta pestaña",
        Msg::ApplyButton => "Aplicar",
        Msg::NoColor => "Sin color",
        Msg::SaveButton => "Guardar",
        Msg::UsePathButton => "Usar ruta",
        Msg::CancelButton => "Cancelar",
        Msg::TabRenamed => "Pestaña renombrada",
        Msg::NameResetToPath => "Nombre restablecido a la ruta actual",
        Msg::InvalidColor => "Color inválido, usa #RRGGBB",
        Msg::SplitModalTitle => "Dividir panel",
        Msg::SplitModalDesc => "El panel activo se dividirá en dos con su propia shell.",
        Msg::SplitSideBySideButton => "▢  Lado a lado",
        Msg::SplitVerticalHint => "Divisor vertical: dos paneles en columnas",
        Msg::SplitTopBottomButton => "▤  Arriba y abajo",
        Msg::SplitHorizontalHint => "Divisor horizontal: dos paneles apilados",
        Msg::SplitDragHint => "Arrastra el divisor para cambiar el tamaño cuando quieras.",

        // Action toasts
        Msg::ThemeApplied => "Tema aplicado: {}",
        Msg::ShortcutUpdated => "Atajo actualizado: {}",
        Msg::ShortcutResetOne => "Atajo restablecido: {}",
        Msg::ShortcutsResetAll => "Atajos restablecidos",
        Msg::ShortcutInUse => "Esa combinación ya está asignada a «{}»",
        Msg::ShortcutNeedsModifier => "Añade al menos Ctrl, Alt o Shift a la combinación",
        Msg::UnifiedPromptOn => "Prompt unificado activado (nuevas pestañas)",
        Msg::UnifiedPromptOff => "Prompt del sistema activado (nuevas pestañas)",
        Msg::StartupDirUserHome => "Directorio inicial: carpeta de usuario",
        Msg::StartupDirUpdated => "Directorio inicial actualizado",
        Msg::StartupDirInvalid => "La ruta no existe o no es un directorio",
        Msg::ShellSystemDefault => "Shell por defecto del sistema",
        Msg::ShellUpdated => "Shell actualizada (se usa en nuevas pestañas)",
        Msg::ShellNotFound => "El ejecutable no existe",
        Msg::LanguageChangedTo => "Idioma cambiado a {}",

        // Shortcut labels
        Msg::ShortcutNewTab => "Nueva pestaña",
        Msg::ShortcutCloseTab => "Cerrar pestaña",
        Msg::ShortcutNextTab => "Pestaña siguiente",
        Msg::ShortcutPrevTab => "Pestaña anterior",
        Msg::ShortcutRenameTab => "Renombrar pestaña",
        Msg::ShortcutSplitVertical => "Dividir en vertical (lado a lado)",
        Msg::ShortcutSplitHorizontal => "Dividir en horizontal (arriba/abajo)",
        Msg::ShortcutSplitMenu => "Abrir menú de división",
        Msg::ShortcutClosePane => "Cerrar panel activo",
        Msg::ShortcutCloseWindow => "Cerrar ventana actual",
        Msg::ShortcutFocusLeft => "Mover foco al panel izquierdo",
        Msg::ShortcutFocusRight => "Mover foco al panel derecho",
        Msg::ShortcutFocusUp => "Mover foco al panel superior",
        Msg::ShortcutFocusDown => "Mover foco al panel inferior",
        Msg::ShortcutResizeLeft => "Mover divisor a la izquierda",
        Msg::ShortcutResizeRight => "Mover divisor a la derecha",
        Msg::ShortcutResizeUp => "Mover divisor hacia arriba",
        Msg::ShortcutResizeDown => "Mover divisor hacia abajo",
        Msg::ShortcutOpenSettings => "Abrir ajustes",
        Msg::ShortcutZoomIn => "Aumentar tamaño de fuente",
        Msg::ShortcutZoomOut => "Reducir tamaño de fuente",
        Msg::ShortcutZoomReset => "Restablecer tamaño de fuente",

        // Settings nav and pages
        Msg::NavThemes => "Temas",
        Msg::NavAppearance => "Apariencia",
        Msg::NavGeneral => "Configuración",
        Msg::NavShortcuts => "Atajos",
        Msg::NavHelp => "Ayuda",
        Msg::SettingsTitle => "Ajustes",
        Msg::CloseButton => "Cerrar",
        Msg::ThemesPageTitle => "Temas",
        Msg::ThemesPageDesc => {
            "Elige los colores de la terminal; el prompt unificado siempre usa los del tema activo."
        }
        Msg::ThemeButtonApply => "Aplicar",
        Msg::ThemeButtonActive => "Activo",
        Msg::AppearancePageTitle => "Apariencia",
        Msg::AppearancePageDesc => "Fuente, cursor y prompt.",
        Msg::FontSectionTitle => "Tamaño de fuente",
        Msg::ResetButton => "Restablecer",
        Msg::CursorSectionTitle => "Cursor",
        Msg::CursorSectionDesc => {
            "Estilo del cursor en el panel activo. Se vuelve hueco cuando la ventana pierde el foco."
        }
        Msg::PromptSectionTitle => "Prompt",
        Msg::PromptSectionDesc => {
            "Prompt unificado de Glyph con los colores del tema activo: idéntico en macOS, Ubuntu, Pop!_OS, Kali, etc. Muestra usuario@host, ruta y rama de git, y el ❯ se vuelve rojo si el comando anterior falló. Aplica a zsh y bash en nuevas pestañas; fish mantiene el suyo."
        }
        Msg::UnifiedPromptCheckbox => "Usar el prompt unificado de Glyph",
        Msg::StyleLabel => "Estilo",
        Msg::PreviewLabel => "Vista previa",
        Msg::LanguageSectionTitle => "Idioma",
        Msg::LanguageSectionDesc => "Idioma de la interfaz. El cambio se aplica al instante.",
        Msg::GeneralPageTitle => "Configuración",
        Msg::GeneralPageDesc => "Comportamiento de la terminal: arranque, shell, selección e historial.",
        Msg::InheritTabDirectory => "Abrir nuevas pestañas en el directorio del panel activo",
        Msg::StartupDirSection => "Directorio inicial",
        Msg::StartupDirDesc => {
            "Directorio al iniciar Glyph y cuando no se herede la ruta del panel activo. Si se deja vacío, se usa la carpeta de usuario."
        }
        Msg::PathLabel => "Ruta",
        Msg::PathExampleWin => "Opcional · ej: C:\\Users\\tu-usuario\\proyectos",
        Msg::PathExampleUnix => "Opcional · ej: /home/tu-usuario/proyectos",
        Msg::ShellSection => "Shell",
        Msg::ShellDesc => "Comando de shell para nuevas pestañas. Vacío = shell por defecto del sistema.",
        Msg::ShellExampleWin => "Opcional · ej: pwsh.exe",
        Msg::ShellExampleUnix => "Opcional · ej: /usr/bin/fish",
        Msg::SelectionSectionTitle => "Selección",
        Msg::CommandHistoryTitle => "Historial de comandos",
        Msg::CommandHistoryToggle => "Desactivar historial",
        Msg::CommandHistoryHint => "Al marcar esta casilla, Glyph borra su historial de sesión y deja de registrar comandos y mostrar sugerencias. El historial de la shell se mantiene intacto.",
        Msg::RenderTitle => "Renderizado",
        Msg::RenderAuto => "Automático",
        Msg::RenderHardware => "Aceleración gráfica",
        Msg::RenderSoftware => "Software (CPU)",
        Msg::RenderAutoHint => "Usa la CPU en máquinas virtuales detectadas y el controlador del sistema en los demás equipos. Respeta LIBGL_ALWAYS_SOFTWARE.",
        Msg::RenderHwHint => "Prefiere la aceleración gráfica si el controlador la admite.",
        Msg::RenderSwHint => "Usa la CPU. Puede acelerar el arranque en máquinas virtuales.",
        Msg::RenderRestart => "El cambio se aplica al volver a abrir Glyph.",
        Msg::CopyOnSelectCheckbox => "Copiar automáticamente al seleccionar",
        Msg::ScrollbackSection => "Scrollback",
        Msg::ScrollbackDesc => {
            "Líneas de historial que conservan todos los paneles; el cambio se aplica al instante."
        }
        Msg::ScrollbackCurrent => "Actual: {} líneas",

        // Shortcuts page
        Msg::ShortcutsPageTitle => "Atajos",
        Msg::ShortcutsPageDesc => {
            "Haz clic en una combinación y pulsa la nueva. Esc cancela la grabación. Los atajos se guardan al instante."
        }
        Msg::RecordingHint => "Grabando «{}»: pulsa la combinación (Esc para cancelar).",
        Msg::RecordingPlaceholder => "Pulsa una combinación…",
        Msg::ResetShortcutHover => "Restablecer atajo predeterminado",
        Msg::ResetAllShortcutsButton => "Restablecer todos los atajos",
        Msg::ShortcutsFixedNote => {
            "Copiar/pegar (Ctrl+Shift+C / V), el zoom con Ctrl+rueda y el cambio rápido de pestaña son fijos y no se pueden reasignar aquí."
        }
        Msg::GroupTabs => "Pestañas",
        Msg::GroupPaneSplitting => "División de paneles",
        Msg::GroupPaneFocus => "Moverse entre paneles",
        Msg::GroupPaneResize => "Redimensionar paneles",
        Msg::GroupApp => "Aplicación",

        // Help page
        Msg::HelpPageTitle => "Ayuda",
        Msg::HelpPageDesc => "Guía rápida de atajos, ratón y funciones de Glyph.",
        Msg::HelpKeyboardSection => "Atajos de teclado",
        Msg::HelpSwitchTabs => "Cambiar de pestaña",
        Msg::HelpGoToTab => "Ir a pestaña específica",
        Msg::HelpMoveBetweenPanes => "Moverse entre paneles",
        Msg::HelpMoveDividers => "Mover divisores",
        Msg::HelpAcceptSuggestion => "Aceptar sugerencia inline",
        Msg::HelpCommandHistory => "Historial de comandos",
        Msg::HelpCopyPaste => "Copiar / pegar",
        Msg::HelpContinuousZoom => "Zoom continuo",
        Msg::HelpMouseSection => "Ratón y selección",
        Msg::HelpMouseDrag => "Arrastrar",
        Msg::HelpMouseDragDesc => "Seleccionar texto",
        Msg::HelpMouseWord => "Doble clic en texto",
        Msg::HelpMouseWordDesc => "Seleccionar palabra",
        Msg::HelpMouseTriple => "Triple clic",
        Msg::HelpMouseTripleDesc => "Seleccionar línea (sin el prompt)",
        Msg::HelpMouseUrl => "⌘/Win + clic en URL",
        Msg::HelpMouseUrlDesc => "Abrir en el navegador",
        Msg::HelpMousePaneMenu => "Clic derecho en panel",
        Msg::HelpMousePaneMenuDesc => "Copiar / pegar / limpiar",
        Msg::HelpMouseTabDouble => "Doble clic en pestaña",
        Msg::HelpMouseTabDoubleDesc => "Renombrar y colorear",
        Msg::HelpMouseTabMenu => "Clic derecho en pestaña",
        Msg::HelpMouseTabMenuDesc => "Menú de pestaña",
        Msg::HelpMouseBarDouble => "Doble clic en la barra",
        Msg::HelpMouseBarDoubleDesc => "Maximizar / restaurar",
        Msg::HelpMouseScroll => "Scroll",
        Msg::HelpMouseScrollDesc => "Desplazar historial",
        Msg::HelpMouseZoom => "Ctrl+scroll",
        Msg::HelpMouseZoomDesc => "Zoom de fuente",
        Msg::HelpSuggestionsSection => "Sugerencias inline",
        Msg::HelpSuggestionsBody => {
            "Si el historial de Glyph está activo, las sugerencias se basan en los comandos de la shell y del panel actual."
        }
        Msg::HelpSuggestionsAccept => {
            "Pulsa Tab o → para aceptar la sugerencia (Ctrl+→ acepta solo una palabra), o sigue escribiendo para ignorarla."
        }
        Msg::HelpCustomSection => "Personalización",
        Msg::HelpCustomThemes => "• Temas: 15 temas predefinidos con colores armónicos",
        Msg::HelpCustomFont => "• Fuente: ajusta el tamaño con Ctrl+rueda, Ctrl+=/- o los botones A-/A+",
        Msg::HelpCustomTabs => "• Pestañas: renombra y asigna colores personalizados",
        Msg::HelpCustomScrollback => "• Scrollback: hasta 10.000 líneas de historial",
        Msg::HelpAuthorSection => "Autoría",
        Msg::HelpAuthorBody => "Glyph Terminal creado por Maalfer.",

        // Tab titles
        Msg::NewTabTitle => "Nueva Pestaña - {}",

        // Theme descriptions
        Msg::ThemeDescDark => "Oscuro moderno y limpio",
        Msg::ThemeDescTokyoNight => "Azul noche inspirado en Tokio",
        Msg::ThemeDescCatppuccin => "Suave, pastel y cómodo",
        Msg::ThemeDescDracula => "El clásico púrpura vibrante",
        Msg::ThemeDescGruvbox => "Retro cálido de contraste medio",
        Msg::ThemeDescOneDark => "El gris azulado de Atom",
        Msg::ThemeDescRosePine => "Elegante, apagado y rosado",
        Msg::ThemeDescEverforest => "Verde bosque relajante",
        Msg::ThemeDescKanagawa => "Tinta japonesa azul y crema",
        Msg::ThemeDescNord => "Azules fríos del norte",
        Msg::ThemeDescMonokai => "Contraste cálido clásico",
        Msg::ThemeDescCyberpunk => "Neón rosa y verde sobre negro",
        Msg::ThemeDescSolarizedDark => "Paleta Solarized para sesiones largas",
        Msg::ThemeDescLight => "Tema claro para entornos iluminados",
        Msg::ThemeDescSolarizedLight => "Solarized en versión clara",
        Msg::ThemeDescCustom => "Tema personalizado",

        // Style labels
        Msg::StyleArrow => "Flecha",
        Msg::StyleBlock => "Bloque",
        Msg::StyleGlyphBoxes => "Glyph (cajas)",
        Msg::WordBlock => "Bloque",
        Msg::WordBar => "Barra",
        Msg::WordUnderline => "Subrayado",

        // Native macOS menu bar
        Msg::MenuAbout => "Acerca de Glyph Terminal",
        Msg::MenuSettings => "Ajustes…",
        Msg::MenuServices => "Servicios",
        Msg::MenuHideApp => "Ocultar Glyph Terminal",
        Msg::MenuHideOthers => "Ocultar otros",
        Msg::MenuShowAll => "Mostrar todo",
        Msg::MenuQuit => "Salir de Glyph Terminal",
        Msg::MenuWindow => "Ventana",
        Msg::MenuFullscreen => "Pantalla completa",

        // CLI
        Msg::CliTagline => "Terminal moderna escrita en Rust",
        Msg::CliUsage => "Uso: glyph-terminal [OPCIÓN] [RUTA]",
        Msg::CliHelpIntro => "Sin opciones abre la ventana de Glyph Terminal.",
        Msg::CliHelpPathLine => "RUTA puede ser una carpeta o un script de shell.",
        Msg::CliHelpOptions => "Opciones:",
        Msg::CliHelpVersion => "Muestra la versión y sale",
        Msg::CliHelpHelp => "Muestra esta ayuda y sale",
        Msg::CliHelpCwd => "Abrir la terminal en la carpeta DIR",
        Msg::CliMissingDir => "Falta la carpeta después de --cwd",
        Msg::CliTryHelp => "Prueba 'glyph-terminal --help' para ver las opciones disponibles.",
        Msg::CliUnknownArg => "Argumento desconocido: {}",
    }
}

fn en(key: Msg) -> &'static str {
    match key {
        // Tabs, panes and windows
        Msg::TabClosed => "Tab closed",
        Msg::PaneClosed => "Pane closed",
        Msg::PaneProcessExited => "A tab/pane process exited",
        Msg::PaneSplitCols => "Pane split (columns)",
        Msg::PaneSplitRows => "Pane split (rows)",
        Msg::SplitFailed => "Could not split: {}",
        Msg::NewTabCreated => "New tab {}",
        Msg::NewTabFailed => "Could not create tab: {}",
        Msg::CloseTerminalHover => "Close terminal",
        Msg::CloseTabHover => "Close tab",
        Msg::NewTabHover => "New tab ({})",
        Msg::SettingsHover => "Settings ({})",
        Msg::MenuRenameTab => "Rename tab",
        Msg::MenuSplitSide => "Split side by side",
        Msg::MenuSplitTopBottom => "Split top and bottom",
        Msg::MenuRemoveColor => "Remove color",
        Msg::MenuCloseTab => "Close tab",
        Msg::MenuClosePane => "Close pane",
        Msg::TabColorRemoved => "Tab color removed",
        Msg::MenuCopy => "Copy        (Ctrl+Shift+C)",
        Msg::MenuPaste => "Paste        (Ctrl+Shift+V)",
        Msg::MenuSelectAll => "Select all",
        Msg::MenuClearSelection => "Clear selection",
        Msg::MenuClear => "Clear",
        Msg::NothingToCopy => "Nothing selected to copy",
        Msg::Copied => "Copied",
        Msg::PasteFailed => "Could not paste",
        Msg::Pasted => "Pasted",
        Msg::ClipboardReadFailed => "Could not read the clipboard",
        Msg::ClipboardReadFailedHint => "Could not read the clipboard (use Ctrl+Shift+V)",
        Msg::OpeningUrl => "Opening {}",
        Msg::DropNotAFile => "The dropped item is not a file",
        Msg::PathInserted => "Path inserted",
        Msg::PathsInserted => "{} paths inserted",
        Msg::DropHintPlural => "Drop to insert {} paths",
        Msg::DropHintOne => "Drop to insert the path",
        Msg::WindowMinimize => "Minimize",
        Msg::WindowMaximizeRestore => "Maximize / Restore",
        Msg::WindowClose => "Close",
        Msg::CloseWithEsc => "Close (Esc)",

        // Rename / split modals
        Msg::RenameModalTitle => "Rename tab",
        Msg::RenameModalNameHint => "Visible name for this tab",
        Msg::RenameModalNameExample => "e.g. frontend, logs, ssh",
        Msg::TabColorTitle => "Tab color",
        Msg::TabColorHint => "Pick a color for this tab",
        Msg::ApplyButton => "Apply",
        Msg::NoColor => "No color",
        Msg::SaveButton => "Save",
        Msg::UsePathButton => "Use path",
        Msg::CancelButton => "Cancel",
        Msg::TabRenamed => "Tab renamed",
        Msg::NameResetToPath => "Name reset to current path",
        Msg::InvalidColor => "Invalid color, use #RRGGBB",
        Msg::SplitModalTitle => "Split pane",
        Msg::SplitModalDesc => "The active pane will split in two with its own shell.",
        Msg::SplitSideBySideButton => "▢  Side by side",
        Msg::SplitVerticalHint => "Vertical divider: two side-by-side panes",
        Msg::SplitTopBottomButton => "▤  Top and bottom",
        Msg::SplitHorizontalHint => "Horizontal divider: two stacked panes",
        Msg::SplitDragHint => "Drag the divider to resize anytime.",

        // Action toasts
        Msg::ThemeApplied => "Theme applied: {}",
        Msg::ShortcutUpdated => "Shortcut updated: {}",
        Msg::ShortcutResetOne => "Shortcut reset: {}",
        Msg::ShortcutsResetAll => "Shortcuts reset",
        Msg::ShortcutInUse => "That combination is already assigned to “{}”",
        Msg::ShortcutNeedsModifier => "Add at least Ctrl, Alt or Shift to the combination",
        Msg::UnifiedPromptOn => "Unified prompt enabled (new tabs)",
        Msg::UnifiedPromptOff => "System prompt enabled (new tabs)",
        Msg::StartupDirUserHome => "Startup dir: user home",
        Msg::StartupDirUpdated => "Startup dir updated",
        Msg::StartupDirInvalid => "Path does not exist or is not a directory",
        Msg::ShellSystemDefault => "System default shell",
        Msg::ShellUpdated => "Shell updated (used in new tabs)",
        Msg::ShellNotFound => "The executable does not exist",
        Msg::LanguageChangedTo => "Language changed to {}",

        // Shortcut labels
        Msg::ShortcutNewTab => "New tab",
        Msg::ShortcutCloseTab => "Close tab",
        Msg::ShortcutNextTab => "Next tab",
        Msg::ShortcutPrevTab => "Previous tab",
        Msg::ShortcutRenameTab => "Rename tab",
        Msg::ShortcutSplitVertical => "Split vertically (side by side)",
        Msg::ShortcutSplitHorizontal => "Split horizontally (top/bottom)",
        Msg::ShortcutSplitMenu => "Open split menu",
        Msg::ShortcutClosePane => "Close active pane",
        Msg::ShortcutCloseWindow => "Close current window",
        Msg::ShortcutFocusLeft => "Move focus to the left pane",
        Msg::ShortcutFocusRight => "Move focus to the right pane",
        Msg::ShortcutFocusUp => "Move focus to the top pane",
        Msg::ShortcutFocusDown => "Move focus to the bottom pane",
        Msg::ShortcutResizeLeft => "Move divider left",
        Msg::ShortcutResizeRight => "Move divider right",
        Msg::ShortcutResizeUp => "Move divider up",
        Msg::ShortcutResizeDown => "Move divider down",
        Msg::ShortcutOpenSettings => "Open settings",
        Msg::ShortcutZoomIn => "Increase font size",
        Msg::ShortcutZoomOut => "Decrease font size",
        Msg::ShortcutZoomReset => "Reset font size",

        // Settings nav and pages
        Msg::NavThemes => "Themes",
        Msg::NavAppearance => "Appearance",
        Msg::NavGeneral => "General",
        Msg::NavShortcuts => "Shortcuts",
        Msg::NavHelp => "Help",
        Msg::SettingsTitle => "Settings",
        Msg::CloseButton => "Close",
        Msg::ThemesPageTitle => "Themes",
        Msg::ThemesPageDesc => {
            "Pick the terminal colors; the unified prompt always uses the active theme's."
        }
        Msg::ThemeButtonApply => "Apply",
        Msg::ThemeButtonActive => "Active",
        Msg::AppearancePageTitle => "Appearance",
        Msg::AppearancePageDesc => "Font, cursor and prompt.",
        Msg::FontSectionTitle => "Font size",
        Msg::ResetButton => "Reset",
        Msg::CursorSectionTitle => "Cursor",
        Msg::CursorSectionDesc => {
            "Cursor style in the active pane. Turns hollow when the window loses focus."
        }
        Msg::PromptSectionTitle => "Prompt",
        Msg::PromptSectionDesc => {
            "Glyph's unified prompt with the active theme colors: identical on macOS, Ubuntu, Pop!_OS, Kali, etc. Shows user@host, path and git branch, and the ❯ turns red when the previous command failed. Applies to zsh and bash in new tabs; fish keeps its own."
        }
        Msg::UnifiedPromptCheckbox => "Use Glyph's unified prompt",
        Msg::StyleLabel => "Style",
        Msg::PreviewLabel => "Preview",
        Msg::LanguageSectionTitle => "Language",
        Msg::LanguageSectionDesc => "Interface language. Applied immediately.",
        Msg::GeneralPageTitle => "General",
        Msg::GeneralPageDesc => "Terminal behavior: startup, shell, selection and history.",
        Msg::InheritTabDirectory => "Open new tabs in the active pane’s directory",
        Msg::StartupDirSection => "Startup directory",
        Msg::StartupDirDesc => {
            "Directory for startup and tabs that do not inherit a path. Leave empty to use your home folder."
        }
        Msg::PathLabel => "Path",
        Msg::PathExampleWin => "Optional · e.g. C:\\Users\\you\\projects",
        Msg::PathExampleUnix => "Optional · e.g. /home/you/projects",
        Msg::ShellSection => "Shell",
        Msg::ShellDesc => "Shell command for new tabs. Empty = system default shell.",
        Msg::ShellExampleWin => "Optional · e.g. pwsh.exe",
        Msg::ShellExampleUnix => "Optional · e.g. /usr/bin/fish",
        Msg::SelectionSectionTitle => "Selection",
        Msg::CommandHistoryTitle => "Command history",
        Msg::CommandHistoryToggle => "Disable history",
        Msg::CommandHistoryHint => "Checking this box clears Glyph’s session history and stops recording commands and showing suggestions. Shell history is unaffected.",
        Msg::RenderTitle => "Rendering",
        Msg::RenderAuto => "Automatic",
        Msg::RenderHardware => "Hardware acceleration",
        Msg::RenderSoftware => "Software (CPU)",
        Msg::RenderAutoHint => "Use the CPU in detected virtual machines and the system driver elsewhere. Respects LIBGL_ALWAYS_SOFTWARE.",
        Msg::RenderHwHint => "Prefer hardware acceleration when supported by the driver.",
        Msg::RenderSwHint => "Use the CPU. This may speed up startup in virtual machines.",
        Msg::RenderRestart => "Restart Glyph to apply this change.",
        Msg::CopyOnSelectCheckbox => "Automatically copy on selection",
        Msg::ScrollbackSection => "Scrollback",
        Msg::ScrollbackDesc => {
            "History lines kept by all panes; the change applies immediately."
        }
        Msg::ScrollbackCurrent => "Current: {} lines",

        // Shortcuts page
        Msg::ShortcutsPageTitle => "Shortcuts",
        Msg::ShortcutsPageDesc => {
            "Click a combination and press the new one. Esc cancels recording. Shortcuts save instantly."
        }
        Msg::RecordingHint => "Recording “{}”: press the combination (Esc to cancel).",
        Msg::RecordingPlaceholder => "Press a combination…",
        Msg::ResetShortcutHover => "Reset to the default shortcut",
        Msg::ResetAllShortcutsButton => "Reset all shortcuts",
        Msg::ShortcutsFixedNote => {
            "Copy/paste (Ctrl+Shift+C / V), Ctrl+wheel zoom and quick tab switching are fixed and cannot be rebound here."
        }
        Msg::GroupTabs => "Tabs",
        Msg::GroupPaneSplitting => "Pane splitting",
        Msg::GroupPaneFocus => "Moving between panes",
        Msg::GroupPaneResize => "Resizing panes",
        Msg::GroupApp => "Application",

        // Help page
        Msg::HelpPageTitle => "Help",
        Msg::HelpPageDesc => "Quick guide to Glyph shortcuts, mouse and features.",
        Msg::HelpKeyboardSection => "Keyboard shortcuts",
        Msg::HelpSwitchTabs => "Switch tabs",
        Msg::HelpGoToTab => "Go to a specific tab",
        Msg::HelpMoveBetweenPanes => "Move between panes",
        Msg::HelpMoveDividers => "Move dividers",
        Msg::HelpAcceptSuggestion => "Accept inline suggestion",
        Msg::HelpCommandHistory => "Command history",
        Msg::HelpCopyPaste => "Copy / paste",
        Msg::HelpContinuousZoom => "Continuous zoom",
        Msg::HelpMouseSection => "Mouse and selection",
        Msg::HelpMouseDrag => "Drag",
        Msg::HelpMouseDragDesc => "Select text",
        Msg::HelpMouseWord => "Double-click on text",
        Msg::HelpMouseWordDesc => "Select word",
        Msg::HelpMouseTriple => "Triple-click",
        Msg::HelpMouseTripleDesc => "Select line (without the prompt)",
        Msg::HelpMouseUrl => "⌘/Win + click on URL",
        Msg::HelpMouseUrlDesc => "Open in the browser",
        Msg::HelpMousePaneMenu => "Right-click on pane",
        Msg::HelpMousePaneMenuDesc => "Copy / paste / clear",
        Msg::HelpMouseTabDouble => "Double-click on tab",
        Msg::HelpMouseTabDoubleDesc => "Rename and recolor",
        Msg::HelpMouseTabMenu => "Right-click on tab",
        Msg::HelpMouseTabMenuDesc => "Tab menu",
        Msg::HelpMouseBarDouble => "Double-click on the bar",
        Msg::HelpMouseBarDoubleDesc => "Maximize / restore",
        Msg::HelpMouseScroll => "Scroll",
        Msg::HelpMouseScrollDesc => "Scroll history",
        Msg::HelpMouseZoom => "Ctrl+scroll",
        Msg::HelpMouseZoomDesc => "Font zoom",
        Msg::HelpSuggestionsSection => "Inline suggestions",
        Msg::HelpSuggestionsBody => {
            "When Glyph history is enabled, suggestions use commands from your shell and the current pane."
        }
        Msg::HelpSuggestionsAccept => {
            "Press Tab or → to accept the suggestion (Ctrl+→ accepts one word only), or keep typing to ignore it."
        }
        Msg::HelpCustomSection => "Customization",
        Msg::HelpCustomThemes => "• Themes: 15 predefined themes with harmonious colors",
        Msg::HelpCustomFont => "• Font: resize with Ctrl+wheel, Ctrl+=/- or the A-/A+ buttons",
        Msg::HelpCustomTabs => "• Tabs: rename and assign custom colors",
        Msg::HelpCustomScrollback => "• Scrollback: up to 10,000 history lines",
        Msg::HelpAuthorSection => "Author",
        Msg::HelpAuthorBody => "Glyph Terminal created by Maalfer.",

        // Tab titles
        Msg::NewTabTitle => "New Tab - {}",

        // Theme descriptions
        Msg::ThemeDescDark => "Clean modern dark",
        Msg::ThemeDescTokyoNight => "Tokyo-inspired night blue",
        Msg::ThemeDescCatppuccin => "Soft, pastel and comfortable",
        Msg::ThemeDescDracula => "The classic vibrant purple",
        Msg::ThemeDescGruvbox => "Warm retro, medium contrast",
        Msg::ThemeDescOneDark => "Atom's blue-gray",
        Msg::ThemeDescRosePine => "Elegant, muted and rosy",
        Msg::ThemeDescEverforest => "Relaxing forest green",
        Msg::ThemeDescKanagawa => "Japanese ink, blue and cream",
        Msg::ThemeDescNord => "Cool northern blues",
        Msg::ThemeDescMonokai => "Classic warm contrast",
        Msg::ThemeDescCyberpunk => "Pink and green neon on black",
        Msg::ThemeDescSolarizedDark => "Solarized palette for long sessions",
        Msg::ThemeDescLight => "Light theme for bright environments",
        Msg::ThemeDescSolarizedLight => "Solarized in its light version",
        Msg::ThemeDescCustom => "Custom theme",

        // Style labels
        Msg::StyleArrow => "Arrow",
        Msg::StyleBlock => "Block",
        Msg::StyleGlyphBoxes => "Glyph (boxes)",
        Msg::WordBlock => "Block",
        Msg::WordBar => "Bar",
        Msg::WordUnderline => "Underline",

        // Native macOS menu bar
        Msg::MenuAbout => "About Glyph Terminal",
        Msg::MenuSettings => "Settings…",
        Msg::MenuServices => "Services",
        Msg::MenuHideApp => "Hide Glyph Terminal",
        Msg::MenuHideOthers => "Hide Others",
        Msg::MenuShowAll => "Show All",
        Msg::MenuQuit => "Quit Glyph Terminal",
        Msg::MenuWindow => "Window",
        Msg::MenuFullscreen => "Enter Full Screen",

        // CLI
        Msg::CliTagline => "A modern terminal emulator written in Rust",
        Msg::CliUsage => "Usage: glyph-terminal [OPTION] [PATH]",
        Msg::CliHelpIntro => "With no options, opens the Glyph Terminal window.",
        Msg::CliHelpPathLine => "PATH can be a folder or a shell script.",
        Msg::CliHelpOptions => "Options:",
        Msg::CliHelpVersion => "Show the version and exit",
        Msg::CliHelpHelp => "Show this help and exit",
        Msg::CliHelpCwd => "Open the terminal in directory DIR",
        Msg::CliMissingDir => "Missing directory after --cwd",
        Msg::CliTryHelp => "Try 'glyph-terminal --help' to see the available options.",
        Msg::CliUnknownArg => "Unknown argument: {}",
    }
}
