//! Renderer preference for Linux with Mesa. Set once before any workers start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Auto,
    Hardware,
    Software,
}

impl Mode {
    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "hardware" => Self::Hardware,
            "software" => Self::Software,
            _ => Self::Auto,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Hardware => "hardware",
            Self::Software => "software",
        }
    }

    #[cfg(target_os = "linux")]
    pub fn label(self) -> &'static str {
        use crate::i18n::{tr, Msg};
        match self {
            Self::Auto => tr(Msg::RenderAuto),
            Self::Hardware => tr(Msg::RenderHardware),
            Self::Software => tr(Msg::RenderSoftware),
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::Mode;
    use std::{env, ffi::OsString, sync::OnceLock};

    const KEY: &str = "LIBGL_ALWAYS_SOFTWARE";
    static ORIGINAL: OnceLock<Option<OsString>> = OnceLock::new();

    // Only match guest identifiers. Vendors like Microsoft and Oracle
    // also ship physical machines, so a vendor name alone isn't enough.
    fn virtual_machine(vendor: &str, product: &str) -> bool {
        let vendor = vendor.trim().to_ascii_lowercase();
        let product = product.trim().to_ascii_lowercase();
        vendor.starts_with("vmware")
            || matches!(vendor.as_str(), "qemu" | "xen" | "innotek gmbh" | "parallels software international inc.")
            || product.starts_with("vmware")
            || product.starts_with("kvm")
            || product.starts_with("parallels virtual")
            || matches!(product.as_str(), "virtualbox" | "hvm domu" | "virtual machine" | "google compute engine" | "openstack nova")
    }

    fn detect_vm() -> bool {
        let vendor = std::fs::read_to_string("/sys/class/dmi/id/sys_vendor").unwrap_or_default();
        let product = std::fs::read_to_string("/sys/class/dmi/id/product_name").unwrap_or_default();
        virtual_machine(&vendor, &product)
    }

    fn software(mode: Mode, inherited: bool, is_vm: bool) -> Option<bool> {
        match mode {
            Mode::Software => Some(true),
            Mode::Hardware => Some(false),
            Mode::Auto if is_vm && !inherited => Some(true),
            Mode::Auto => None,
        }
    }

    pub(crate) fn configure(mode: Mode) {
        let original = env::var_os(KEY);
        let vm = mode == Mode::Auto && original.is_none() && detect_vm();
        let choice = software(mode, original.is_some(), vm);
        if let Some(force) = choice {
            ORIGINAL.set(original).expect("renderer already initialized");
            // Called from main before spawning the PTY, font or graphics threads.
            env::set_var(KEY, if force { "1" } else { "0" });
        }
        if env::var_os("GLYPH_TIMING").is_some() {
            let policy = match (choice, vm) {
                (Some(true), true) => "software (virtual machine)",
                (Some(true), _) => "software",
                (Some(false), _) => "hardware preferred",
                _ => "system/environment",
            };
            eprintln!("Glyph rendering: {} -> {policy}", mode.key());
        }
    }

    // Only Glyph should see our Mesa override. Keep the original value or
    // absence even for tabs/splits created after a change in Settings.
    pub(crate) fn restore_pty(cmd: &mut portable_pty::CommandBuilder) {
        match ORIGINAL.get() {
            Some(Some(value)) => { cmd.env(KEY, value); }
            Some(None) => { cmd.env_remove(KEY); }
            None => {}
        }
    }

    pub(crate) fn helper(program: &str) -> std::process::Command {
        let mut cmd = std::process::Command::new(program);
        match ORIGINAL.get() {
            Some(Some(value)) => { cmd.env(KEY, value); }
            Some(None) => { cmd.env_remove(KEY); }
            None => {}
        }
        cmd
    }

    #[test]
    fn detect_virtual_guests() {
        for (vendor, product) in [
            ("VMware, Inc.\n", ""), ("", "VMware20,1"),
            ("Oracle Corporation", "VirtualBox"), ("QEMU", "Standard PC"),
            ("Red Hat", "KVM"), ("Microsoft Corporation", "Virtual Machine"),
            ("Xen", "HVM domU"), ("", "Parallels Virtual Platform"),
            ("", "Google Compute Engine"), ("", "OpenStack Nova"),
        ] {
            assert!(virtual_machine(vendor, product), "{vendor} {product}");
        }
        for (vendor, product) in [
            ("Lenovo", "ThinkPad"), ("Microsoft Corporation", "Surface"),
            ("Oracle Corporation", ""), ("", ""),
        ] {
            assert!(!virtual_machine(vendor, product));
        }
    }

    #[test]
    fn respect_renderer_overrides() {
        assert_eq!(software(Mode::Auto, false, true), Some(true));
        assert_eq!(software(Mode::Auto, true, true), None);
        assert_eq!(software(Mode::Auto, false, false), None);
        assert_eq!(software(Mode::Software, false, false), Some(true));
        assert_eq!(software(Mode::Hardware, true, true), Some(false));
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux::{configure, helper, restore_pty};

#[test]
fn roundtrip_and_legacy_default() {
    for mode in [Mode::Auto, Mode::Software, Mode::Hardware] {
        assert_eq!(Mode::parse(mode.key()), mode);
    }
    assert_eq!(Mode::parse(""), Mode::Auto);
    assert_eq!(Mode::parse("unknown"), Mode::Auto);
}
