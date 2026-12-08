//! Live sensors for System info (SPEC §4.7): temperatures, fans and power.
//! Linux reads the kernel's hwmon class (Documentation/hwmon/sysfs-interface:
//! `temp*_input` in m°C, `fan*_input` in RPM, `power*_average`/`power*_input`
//! in µW); other systems use the temperatures the OS reports.

use std::path::Path;

use control_sources::ScanCx;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Kind {
    Temp,
    Fan,
    Power,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sensor {
    pub label: String,
    pub kind: Kind,
    /// °C, RPM or W.
    pub value: f32,
    /// The critical/max point when the chip reports one (°C, W).
    pub max: Option<f32>,
}

impl Sensor {
    pub fn text(&self) -> String {
        match self.kind {
            Kind::Temp => format!("{:.0} °C", self.value),
            Kind::Fan => format!("{:.0} rpm", self.value),
            Kind::Power => format!("{:.1} W", self.value),
        }
    }

    /// Where the value sits on its bar (0–1).
    pub fn fraction(&self) -> f32 {
        let top = match self.kind {
            Kind::Temp => self.max.unwrap_or(100.0),
            Kind::Fan => self.max.unwrap_or(6000.0),
            Kind::Power => self.max.unwrap_or(65.0),
        };
        (self.value / top.max(1.0)).clamp(0.0, 1.0)
    }
}

/// A readable name for an hwmon chip.
fn chip_label(chip: &str) -> String {
    match chip {
        "k10temp" | "coretemp" | "zenpower" | "cpu_thermal" => "CPU".into(),
        "amdgpu" | "nouveau" | "radeon" | "i915" | "xe" => "GPU".into(),
        "nvme" => "NVMe".into(),
        "acpitz" => "Board".into(),
        "iwlwifi_1" | "iwlwifi" | "mt7921_phy0" => "Wi-Fi".into(),
        "BAT0" | "BAT1" => "Battery".into(),
        "thinkpad" | "dell_smm" | "asus" | "hp" | "nct6775" | "it87" => "Fans".into(),
        other => other.to_string(),
    }
}

fn read_num(p: &Path) -> Option<f32> {
    std::fs::read_to_string(p).ok()?.trim().parse::<f32>().ok()
}

fn read_str(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// hwmon under `dir` (`/sys/class/hwmon`).
pub fn hwmon(dir: &Path) -> Vec<Sensor> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut chips: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    chips.sort();
    let mut out = Vec::new();
    for c in chips {
        let chip = read_str(&c.join("name")).unwrap_or_default();
        let base = chip_label(&chip);
        let Ok(files) = std::fs::read_dir(&c) else { continue };
        let mut names: Vec<String> = files.flatten().map(|f| f.file_name().to_string_lossy().to_string()).collect();
        names.sort();
        for n in &names {
            let (kind, prefix, scale) = if let Some(p) = n.strip_suffix("_input").filter(|p| p.starts_with("temp")) {
                (Kind::Temp, p, 1000.0)
            } else if let Some(p) = n.strip_suffix("_input").filter(|p| p.starts_with("fan")) {
                (Kind::Fan, p, 1.0)
            } else if let Some(p) = n.strip_suffix("_average").or_else(|| n.strip_suffix("_input")).filter(|p| p.starts_with("power")) {
                if n.ends_with("_input") && names.iter().any(|x| x == &format!("{p}_average")) {
                    continue;
                }
                (Kind::Power, p, 1_000_000.0)
            } else {
                continue;
            };
            let Some(v) = read_num(&c.join(n)) else { continue };
            let value = v / scale;
            if kind == Kind::Temp && !(-40.0..=150.0).contains(&value) {
                continue;
            }
            if kind == Kind::Fan && value <= 0.0 && read_num(&c.join(format!("{prefix}_min"))).is_none() {
                // Fans that read 0 and have no range are usually not connected.
                continue;
            }
            let max = match kind {
                Kind::Temp => read_num(&c.join(format!("{prefix}_crit")))
                    .or_else(|| read_num(&c.join(format!("{prefix}_max"))))
                    .map(|m| m / 1000.0)
                    .filter(|m| *m > 20.0 && *m < 200.0),
                Kind::Fan => read_num(&c.join(format!("{prefix}_max"))).filter(|m| *m > 0.0),
                Kind::Power => read_num(&c.join(format!("{prefix}_cap"))).map(|m| m / 1_000_000.0).filter(|m| *m > 0.0),
            };
            let own = read_str(&c.join(format!("{prefix}_label")));
            let label = match (kind, own) {
                (_, Some(l)) if l != base => format!("{base} {l}"),
                (Kind::Power, _) => format!("{base} power"),
                (Kind::Fan, _) if base == "Fans" => "Fan".to_string(),
                (Kind::Fan, _) => format!("{base} fan"),
                _ => base.clone(),
            };
            out.push(Sensor { label, kind, value, max });
        }
    }
    // Same label twice (two NVMe drives): number them.
    let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
    for s in &out {
        *seen.entry(s.label.clone()).or_default() += 1;
    }
    let mut n: std::collections::BTreeMap<String, usize> = Default::default();
    for s in &mut out {
        if seen[&s.label] > 1 {
            let k = n.entry(s.label.clone()).or_default();
            *k += 1;
            s.label = format!("{} {}", s.label, k);
        }
    }
    out
}

/// Every sensor this computer reports, temperatures first.
pub fn read(cx: &ScanCx) -> Vec<Sensor> {
    let mut v = if cx.os == "linux" {
        hwmon(&cx.sys("/sys/class/hwmon"))
    } else {
        let comps = sysinfo::Components::new_with_refreshed_list();
        comps
            .iter()
            .filter_map(|c| Some(Sensor { label: c.label().to_string(), kind: Kind::Temp, value: c.temperature()?, max: c.critical().or(c.max()) }))
            .filter(|s| s.value > -40.0 && s.value < 150.0)
            .collect()
    };
    v.sort_by_key(|s| match s.kind {
        Kind::Temp => 0,
        Kind::Fan => 1,
        Kind::Power => 2,
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_sources::temp_root;

    fn put(dir: &Path, files: &[(&str, &str)]) {
        std::fs::create_dir_all(dir).unwrap();
        for (n, v) in files {
            std::fs::write(dir.join(n), format!("{v}\n")).unwrap();
        }
    }

    #[test]
    fn hwmon_tree() {
        // Laid out as the kernel exposes it (sysfs-interface), values from a Ryzen laptop.
        let root = temp_root("hwmon");
        let d = root.join("sys/class/hwmon");
        put(&d.join("hwmon0"), &[("name", "acpitz"), ("temp1_input", "51000"), ("temp1_crit", "120000")]);
        put(&d.join("hwmon1"), &[("name", "nvme"), ("temp1_input", "40850"), ("temp1_label", "Composite"), ("temp1_crit", "84850"), ("temp1_max", "81850")]);
        put(&d.join("hwmon2"), &[("name", "k10temp"), ("temp1_input", "62125"), ("temp1_label", "Tctl")]);
        put(
            &d.join("hwmon3"),
            &[
                ("name", "amdgpu"),
                ("temp1_input", "54000"),
                ("temp1_label", "edge"),
                ("power1_average", "18034000"),
                ("power1_input", "18100000"),
                ("power1_cap", "54000000"),
            ],
        );
        put(&d.join("hwmon4"), &[("name", "thinkpad"), ("fan1_input", "2900"), ("fan2_input", "0"), ("temp1_input", "-128000")]);
        let v = hwmon(&d);
        let labels: Vec<&str> = v.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["Board", "NVMe Composite", "CPU Tctl", "GPU power", "GPU edge", "Fan"]);
        let gpu_power = v.iter().find(|s| s.kind == Kind::Power).unwrap();
        assert!((gpu_power.value - 18.034).abs() < 0.01, "{gpu_power:?}");
        assert_eq!(gpu_power.max, Some(54.0));
        assert_eq!(v.iter().find(|s| s.label == "NVMe Composite").unwrap().max, Some(84.85));
        assert_eq!(v.iter().find(|s| s.kind == Kind::Fan).unwrap().text(), "2900 rpm");
        assert_eq!(v[2].text(), "62 °C");
    }

    #[test]
    fn same_labels_numbered() {
        let root = temp_root("hwmon2");
        let d = root.join("sys/class/hwmon");
        put(&d.join("hwmon0"), &[("name", "nvme"), ("temp1_input", "40000")]);
        put(&d.join("hwmon1"), &[("name", "nvme"), ("temp1_input", "45000")]);
        let v = hwmon(&d);
        assert_eq!(v.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["NVMe 1", "NVMe 2"]);
    }
}
