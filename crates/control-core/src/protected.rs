//! The protected list (SPEC §5): packages, processes and services that are
//! hidden by default and need their name typed to remove, or are locked.

use serde::{Deserialize, Serialize};

use crate::model::{Record, SourceId};

/// One pattern: an exact name or a `prefix*`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pattern(pub String);

impl Pattern {
    pub fn matches(&self, name: &str) -> bool {
        let p = self.0.as_str();
        match p.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => p.eq_ignore_ascii_case(name),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Protected {
    pub packages: Vec<Pattern>,
    pub processes: Vec<Pattern>,
    pub services: Vec<Pattern>,
    /// Folders whose contents are protected (macOS `/System`, Windows `C:\Windows`).
    pub paths: Vec<String>,
}

fn pats(v: &[&str]) -> Vec<Pattern> {
    v.iter().map(|s| Pattern((*s).to_string())).collect()
}

impl Protected {
    /// The shipped list per OS. Runtime additions (the login shell's package,
    /// the AUR helper, the display manager in use) come from [`Protected::add_package`].
    pub fn defaults(os: &str) -> Protected {
        match os {
            "linux" => Protected {
                packages: pats(&[
                    "base",
                    "base-devel",
                    "linux",
                    "linux-*",
                    "glibc",
                    "systemd",
                    "systemd-*",
                    "pacman",
                    "pacman-*",
                    "sudo",
                    "bash",
                    "zsh",
                    "fish",
                    "grub",
                    "systemd-boot*",
                    "limine",
                    "refind",
                    "efibootmgr",
                    "mkinitcpio",
                    "mkinitcpio-*",
                    "dracut",
                    "booster",
                    "mesa",
                    "lib32-mesa",
                    "vulkan-radeon",
                    "vulkan-intel",
                    "nvidia",
                    "nvidia-*",
                    "xf86-video-*",
                    "amd-ucode",
                    "intel-ucode",
                    "linux-firmware*",
                    "sddm",
                    "gdm",
                    "lightdm",
                    "ly",
                    "greetd",
                    "hyprland",
                    "sway",
                    "plasma-workspace",
                    "gnome-shell",
                    "xorg-server",
                    "xwayland",
                    "pipewire",
                    "pipewire-*",
                    "wireplumber",
                    "networkmanager",
                    "polkit",
                    "dbus",
                    "dbus-broker*",
                    "coreutils",
                    "util-linux",
                    "filesystem",
                    "shadow",
                    "pam",
                    "openssl",
                    "ca-certificates*",
                    "paru",
                    "paru-bin",
                    "yay",
                    "yay-bin",
                    "xdg-desktop-portal*",
                    "caelestia-shell",
                    "quickshell*",
                    "arcade-link",
                ]),
                processes: pats(&[
                    "systemd",
                    "systemd-*",
                    "init",
                    "Hyprland",
                    "hyprland",
                    "sway",
                    "kwin_wayland",
                    "kwin_x11",
                    "gnome-shell",
                    "Xorg",
                    "Xwayland",
                    "pipewire",
                    "pipewire-pulse",
                    "wireplumber",
                    "dbus-daemon",
                    "dbus-broker*",
                    "sddm",
                    "gdm",
                    "lightdm",
                    "greetd",
                    "polkitd",
                    "NetworkManager",
                    "quickshell",
                    "qs",
                    "caelestia*",
                    "plasmashell",
                    "waybar",
                    "kthreadd",
                    "xdg-desktop-portal*",
                ]),
                services: pats(&[
                    "systemd-*",
                    "dbus.service",
                    "dbus-broker.service",
                    "polkit.service",
                    "NetworkManager.service",
                    "display-manager.service",
                    "sddm.service",
                    "gdm.service",
                    "lightdm.service",
                    "greetd.service",
                    "pipewire*",
                    "wireplumber.service",
                    "getty@*",
                    "user@*",
                    "udisks2.service",
                    "upower.service",
                    "xdg-desktop-portal*",
                ]),
                paths: vec!["/usr/lib".into(), "/boot".into(), "/etc".into()],
            },
            "windows" => Protected {
                packages: pats(&[
                    "Microsoft Visual C++*",
                    "Microsoft .NET*",
                    "Microsoft Windows Desktop Runtime*",
                    "Microsoft ASP.NET*",
                    "Microsoft Edge",
                    "Microsoft Edge WebView2*",
                    "Microsoft.Edge*",
                    "Microsoft.WindowsStore*",
                    "Microsoft.Windows.*",
                    "Microsoft.VCLibs*",
                    "Microsoft.UI.Xaml*",
                    "Microsoft.NET.*",
                    "Microsoft.DesktopAppInstaller*",
                    "Intel(R)*",
                    "NVIDIA*",
                    "AMD Software*",
                    "Realtek*",
                    "Windows Software Development Kit*",
                ]),
                processes: pats(&[
                    "System",
                    "Registry",
                    "smss.exe",
                    "csrss.exe",
                    "wininit.exe",
                    "winlogon.exe",
                    "services.exe",
                    "lsass.exe",
                    "svchost.exe",
                    "explorer.exe",
                    "dwm.exe",
                    "fontdrvhost.exe",
                    "sihost.exe",
                    "ctfmon.exe",
                    "audiodg.exe",
                    "MsMpEng.exe",
                    "Memory Compression",
                ]),
                services: pats(&[
                    "AudioSrv",
                    "Audiosrv",
                    "AudioEndpointBuilder",
                    "BFE",
                    "BrokerInfrastructure",
                    "CryptSvc",
                    "DcomLaunch",
                    "Dhcp",
                    "Dnscache",
                    "EventLog",
                    "gpsvc",
                    "LSM",
                    "mpssvc",
                    "nsi",
                    "Power",
                    "ProfSvc",
                    "RpcEptMapper",
                    "RpcSs",
                    "SamSs",
                    "Schedule",
                    "SystemEventsBroker",
                    "Themes",
                    "UserManager",
                    "Winmgmt",
                    "WinDefend",
                    "wuauserv",
                    "TrustedInstaller",
                    "CoreMessagingRegistrar",
                    "StateRepository",
                ]),
                paths: vec!["C:\\Windows".into()],
            },
            "macos" => Protected {
                packages: pats(&[
                    "com.apple.*",
                    "Safari",
                    "Finder",
                    "App Store",
                    "System Settings",
                    "System Preferences",
                    "Terminal",
                    "Xcode Command Line Tools",
                ]),
                processes: pats(&[
                    "kernel_task",
                    "launchd",
                    "WindowServer",
                    "loginwindow",
                    "Dock",
                    "Finder",
                    "SystemUIServer",
                    "coreaudiod",
                    "cfprefsd",
                    "mds",
                    "mds_stores",
                    "opendirectoryd",
                    "securityd",
                    "syslogd",
                    "logd",
                    "configd",
                    "distnoted",
                    "ControlCenter",
                    "NotificationCenter",
                ]),
                services: pats(&["com.apple.*"]),
                paths: vec!["/System".into(), "/usr/bin".into(), "/usr/lib".into(), "/Library/Apple".into()],
            },
            _ => Protected::default(),
        }
    }

    pub fn add_package(&mut self, name: &str) {
        if !name.is_empty() && !self.packages.iter().any(|p| p.0 == name) {
            self.packages.push(Pattern(name.to_string()));
        }
    }

    pub fn matches(&self, r: &Record) -> bool {
        let id_matches = |n: &str| self.packages.iter().any(|p| p.matches(n));
        match r.source {
            SourceId::Pacman | SourceId::Aur | SourceId::Winget | SourceId::Store | SourceId::Brew | SourceId::Cask => id_matches(&r.id) || id_matches(&r.name),
            SourceId::Bundle | SourceId::Mas | SourceId::Pkg => {
                id_matches(&r.id) || id_matches(&r.name) || r.install_path.as_ref().is_some_and(|p| self.paths.iter().any(|x| p.starts_with(x)))
            }
            SourceId::Registry => id_matches(&r.name) || r.extra("systemComponent") == Some("1") || r.extra("parentKey").is_some(),
            _ => false,
        }
    }

    pub fn process_locked(&self, name: &str) -> bool {
        self.processes.iter().any(|p| p.matches(name))
    }

    pub fn service_locked(&self, unit: &str) -> bool {
        self.services.iter().any(|p| p.matches(unit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    #[test]
    fn linux_defaults() {
        let p = Protected::defaults("linux");
        let r = |id: &str| Record::new(SourceId::Pacman, id, id).with_kind(Kind::System);
        for id in ["linux-cachyos", "glibc", "systemd-libs", "pipewire-pulse", "hyprland", "base", "nvidia-utils"] {
            assert!(p.matches(&r(id)), "{id}");
        }
        for id in ["zed", "obs-studio", "linuxqq", "basex"] {
            assert!(!p.matches(&r(id)), "{id}");
        }
        // Flatpaks and AppImages are never protected by name.
        assert!(!p.matches(&Record::new(SourceId::Flatpak, "linux", "linux")));
        assert!(p.process_locked("Hyprland") && p.process_locked("pipewire") && !p.process_locked("zen-bin"));
        assert!(p.service_locked("systemd-logind.service") && !p.service_locked("docker.service"));
    }

    #[test]
    fn windows_and_macos() {
        let w = Protected::defaults("windows");
        assert!(w.matches(&Record::new(SourceId::Registry, "k", "Microsoft Visual C++ 2015-2022 Redistributable (x64)")));
        assert!(w.matches(&Record::new(SourceId::Winget, "Microsoft.Edge", "Microsoft Edge")));
        assert!(!w.matches(&Record::new(SourceId::Registry, "k", "Discord")));
        assert!(w.process_locked("explorer.exe") && w.process_locked("dwm.exe"));
        let m = Protected::defaults("macos");
        let mut safari = Record::new(SourceId::Bundle, "com.apple.Safari", "Safari");
        safari.install_path = Some("/Applications/Safari.app".into());
        assert!(m.matches(&safari));
        let mut sys = Record::new(SourceId::Bundle, "x", "x");
        sys.install_path = Some("/System/Applications/Chess.app".into());
        assert!(m.matches(&sys));
        assert!(m.process_locked("WindowServer"));
    }

    #[test]
    fn additions() {
        let mut p = Protected::defaults("linux");
        p.add_package("ly-custom");
        p.add_package("ly-custom");
        assert_eq!(p.packages.iter().filter(|x| x.0 == "ly-custom").count(), 1);
    }
}
