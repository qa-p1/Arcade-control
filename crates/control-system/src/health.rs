//! Battery and drive health (SPEC §4.7), all without elevation.

use control_sources::ScanCx;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Battery {
    pub name: String,
    /// Full-charge capacity as a percentage of design capacity.
    pub health: Option<f32>,
    pub cycles: Option<u64>,
    pub charge: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Drive {
    pub model: String,
    pub size: Option<u64>,
    /// "Good", "Failing", "Warning: …", or None when unknown.
    pub status: Option<String>,
    pub temp_c: Option<f32>,
    pub hours: Option<u64>,
}

pub fn batteries(cx: &ScanCx) -> Vec<Battery> {
    match cx.os {
        "linux" => {
            let mut out = Vec::new();
            let Ok(rd) = std::fs::read_dir(cx.sys("/sys/class/power_supply")) else { return out };
            for e in rd.flatten() {
                let p = e.path();
                let rd = |f: &str| std::fs::read_to_string(p.join(f)).ok().map(|s| s.trim().to_string());
                if rd("type").as_deref() != Some("Battery") || rd("scope").as_deref() == Some("Device") {
                    continue;
                }
                let num = |a: &str, b: &str| rd(a).or_else(|| rd(b)).and_then(|v| v.parse::<f64>().ok());
                let full = num("energy_full", "charge_full");
                let design = num("energy_full_design", "charge_full_design");
                out.push(Battery {
                    name: e.file_name().to_string_lossy().into(),
                    health: full.zip(design).filter(|(_, d)| *d > 0.0).map(|(f, d)| (f / d * 100.0) as f32),
                    cycles: rd("cycle_count").and_then(|v| v.parse().ok()).filter(|c| *c > 0),
                    charge: rd("capacity").and_then(|v| v.parse().ok()),
                });
            }
            out
        }
        "windows" => {
            let s = "$f=Get-CimInstance -Namespace root\\wmi -ClassName BatteryFullChargedCapacity -ErrorAction SilentlyContinue;$d=Get-CimInstance -Namespace root\\wmi -ClassName BatteryStaticData -ErrorAction SilentlyContinue;$c=Get-CimInstance -Namespace root\\wmi -ClassName BatteryCycleCount -ErrorAction SilentlyContinue;$b=Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue;ConvertTo-Json -Compress -InputObject @{Full=@($f|ForEach-Object FullChargedCapacity);Design=@($d|ForEach-Object DesignedCapacity);Cycles=@($c|ForEach-Object CycleCount);Charge=@($b|ForEach-Object EstimatedChargeRemaining);Name=@($b|ForEach-Object Name)}";
            control_sources::windows::ps(cx, "battery", s).map(|j| parse_windows_battery(&j)).unwrap_or_default()
        }
        _ => cx.run_ok("ioreg", &["-rn", "AppleSmartBattery", "-a"]).map(|x| parse_mac_battery(&x)).unwrap_or_default(),
    }
}

pub fn parse_windows_battery(json: &str) -> Vec<Battery> {
    let v: serde_json::Value = serde_json::from_str(json.trim().trim_start_matches('\u{feff}')).unwrap_or_default();
    let at = |k: &str, i: usize| v[k].as_array().and_then(|a| a.get(i)).and_then(|x| x.as_f64());
    let n = v["Full"].as_array().map(Vec::len).unwrap_or(0).max(v["Charge"].as_array().map(Vec::len).unwrap_or(0));
    (0..n)
        .map(|i| Battery {
            name: v["Name"].as_array().and_then(|a| a.get(i)).and_then(|x| x.as_str()).unwrap_or("Battery").into(),
            health: at("Full", i).zip(at("Design", i)).filter(|(_, d)| *d > 0.0).map(|(f, d)| (f / d * 100.0) as f32),
            cycles: at("Cycles", i).map(|c| c as u64).filter(|c| *c > 0),
            charge: at("Charge", i).map(|c| c as f32),
        })
        .collect()
}

pub fn parse_mac_battery(xml: &str) -> Vec<Battery> {
    let Ok(v) = plist::from_bytes::<plist::Value>(xml.as_bytes()) else { return Vec::new() };
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b.as_dictionary())
        .map(|d| {
            let n = |k: &str| d.get(k).and_then(|x| x.as_unsigned_integer().or_else(|| x.as_signed_integer().map(|i| i as u64)));
            let full = n("AppleRawMaxCapacity").or(n("NominalChargeCapacity"));
            Battery {
                name: "Battery".into(),
                health: full.zip(n("DesignCapacity")).filter(|(_, d)| *d > 0).map(|(f, d)| f as f32 / d as f32 * 100.0),
                cycles: n("CycleCount"),
                charge: n("CurrentCapacity")
                    .zip(n("MaxCapacity"))
                    .filter(|(_, m)| *m > 0)
                    .map(|(c, m)| if m == 100 { c as f32 } else { c as f32 / m as f32 * 100.0 }),
            }
        })
        .collect()
}

pub fn drives(cx: &ScanCx) -> Vec<Drive> {
    match cx.os {
        "linux" => cx
            .run_ok(
                "busctl",
                &[
                    "--system",
                    "--json=short",
                    "call",
                    "org.freedesktop.UDisks2",
                    "/org/freedesktop/UDisks2",
                    "org.freedesktop.DBus.ObjectManager",
                    "GetManagedObjects",
                ],
            )
            .map(|j| parse_udisks(&j))
            .unwrap_or_default(),
        "windows" => {
            let s = "$o=Get-PhysicalDisk|Select-Object FriendlyName,Size,HealthStatus,OperationalStatus,MediaType;ConvertTo-Json -InputObject @($o) -Compress";
            control_sources::windows::ps(cx, "disks", s).map(|j| parse_physical_disks(&j)).unwrap_or_default()
        }
        _ => {
            let list = cx.run_ok("diskutil", &["list", "-plist", "physical"]).unwrap_or_default();
            let Ok(v) = plist::from_bytes::<plist::Value>(list.as_bytes()) else { return Vec::new() };
            let disks: Vec<String> = v
                .as_dictionary()
                .and_then(|d| d.get("WholeDisks"))
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|s| s.as_string().map(String::from)).collect())
                .unwrap_or_default();
            disks.iter().filter_map(|d| cx.run_ok("diskutil", &["info", "-plist", d]).ok()).filter_map(|x| parse_diskutil(&x)).collect()
        }
    }
}

/// udisks2 `GetManagedObjects` through `busctl --json=short`.
pub fn parse_udisks(json: &str) -> Vec<Drive> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let objs = v["data"].as_array().and_then(|a| a.first()).and_then(|o| o.as_object()).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for (path, ifaces) in objs {
        if !path.starts_with("/org/freedesktop/UDisks2/drives/") {
            continue;
        }
        let d = &ifaces["org.freedesktop.UDisks2.Drive"];
        let g = |i: &serde_json::Value, k: &str| i[k]["data"].clone();
        let mut drive = Drive { model: g(d, "Model").as_str().unwrap_or("").into(), size: g(d, "Size").as_u64(), ..Default::default() };
        let ata = &ifaces["org.freedesktop.UDisks2.Drive.Ata"];
        let nvme = &ifaces["org.freedesktop.UDisks2.NVMe.Controller"];
        if ata.is_object() {
            let failing = g(ata, "SmartFailing").as_bool();
            let bad = g(ata, "SmartNumBadSectors").as_i64().unwrap_or(0);
            drive.status = failing.map(|f| {
                if f {
                    "Failing".into()
                } else if bad > 0 {
                    format!("Warning: {bad} bad sectors")
                } else {
                    "Good".into()
                }
            });
            drive.temp_c = g(ata, "SmartTemperature").as_f64().filter(|k| *k > 0.0).map(|k| (k - 273.15) as f32);
            drive.hours = g(ata, "SmartPowerOnSeconds").as_u64().map(|s| s / 3600);
        } else if nvme.is_object() {
            let warn: Vec<String> =
                g(nvme, "SmartCriticalWarning").as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            drive.status = Some(if warn.is_empty() { "Good".into() } else { format!("Warning: {}", warn.join(", ")) });
            drive.temp_c = g(nvme, "SmartTemperature").as_f64().filter(|k| *k > 0.0).map(|k| (k - 273.15) as f32);
            drive.hours = g(nvme, "SmartPowerOnHours").as_u64();
        }
        out.push(drive);
    }
    out.sort_by(|a, b| a.model.cmp(&b.model));
    out
}

pub fn parse_physical_disks(json: &str) -> Vec<Drive> {
    let v: serde_json::Value = serde_json::from_str(json.trim().trim_start_matches('\u{feff}')).unwrap_or_default();
    v.as_array()
        .into_iter()
        .flatten()
        .map(|d| Drive {
            model: d["FriendlyName"].as_str().unwrap_or("").into(),
            size: d["Size"].as_u64(),
            status: d["HealthStatus"].as_str().map(|h| if h == "Healthy" { "Good".into() } else { format!("Warning: {h}") }),
            ..Default::default()
        })
        .collect()
}

pub fn parse_diskutil(xml: &str) -> Option<Drive> {
    let v = plist::from_bytes::<plist::Value>(xml.as_bytes()).ok()?;
    let d = v.as_dictionary()?;
    let s = d.get("SMARTStatus").and_then(|x| x.as_string()).map(|s| match s {
        "Verified" => "Good".to_string(),
        "Not Supported" => String::new(),
        o => format!("Warning: {o}"),
    });
    Some(Drive {
        model: d.get("MediaName").and_then(|x| x.as_string()).unwrap_or("").into(),
        size: d.get("TotalSize").and_then(|x| x.as_unsigned_integer()),
        status: s.filter(|s| !s.is_empty()),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_sources::fixture;

    #[test]
    fn udisks() {
        let d = parse_udisks(&fixture("udisks/2.10/managed-objects.json"));
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].status.as_deref(), Some("Good"));
        assert_eq!(d[0].hours, Some(8123));
        assert!((d[0].temp_c.unwrap() - 38.85).abs() < 0.1);
        assert_eq!(d[1].status.as_deref(), Some("Warning: 3 bad sectors"));
        assert_eq!(d[1].hours, Some(20000));
    }

    #[test]
    fn batteries_parse() {
        let w = parse_windows_battery(r#"{"Full":[41000],"Design":[50000],"Cycles":[312],"Charge":[87],"Name":["DELL 7FHHV"]}"#);
        assert_eq!(w[0].health, Some(82.0));
        let m = parse_mac_battery(
            r#"<?xml version="1.0"?><plist version="1.0"><array><dict><key>AppleRawMaxCapacity</key><integer>4300</integer><key>DesignCapacity</key><integer>5000</integer><key>CycleCount</key><integer>120</integer><key>CurrentCapacity</key><integer>80</integer><key>MaxCapacity</key><integer>100</integer></dict></array></plist>"#,
        );
        assert_eq!((m[0].health, m[0].cycles, m[0].charge), (Some(86.0), Some(120), Some(80.0)));
        let p = parse_physical_disks(r#"[{"FriendlyName":"NVMe Samsung","Size":1000,"HealthStatus":"Healthy"}]"#);
        assert_eq!(p[0].status.as_deref(), Some("Good"));
    }
}
