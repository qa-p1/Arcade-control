//! Hardware and OS (SPEC §4.7). `control.sysinfo` returns the same JSON shape
//! Box's System Information tool did (operatingSystem, processor, memory,
//! storage, networkInterfaces, gpuInventory, displayInventory, limitations),
//! now with GPUs and displays filled in.

use control_sources::ScanCx;
use serde_json::{json, Value};
use sysinfo::{Disks, Networks, System};

pub fn sysinfo(cx: &ScanCx) -> Value {
    let mut sys = System::new();
    sys.refresh_cpu_all();
    sys.refresh_memory();
    let cpu = sys.cpus().first();
    let disks: Vec<Value> = Disks::new_with_refreshed_list()
        .list()
        .iter()
        .map(|d| {
            json!({
                "name": d.name().to_string_lossy(),
                "mountPoint": d.mount_point().to_string_lossy(),
                "fileSystem": d.file_system().to_string_lossy(),
                "totalBytes": d.total_space(),
                "availableBytes": d.available_space(),
            })
        })
        .collect();
    let nets: Vec<Value> = Networks::new_with_refreshed_list()
        .iter()
        .map(|(n, d)| json!({"name": n, "receivedBytes": d.total_received(), "transmittedBytes": d.total_transmitted()}))
        .collect();
    let gpus = gpus(cx);
    let displays = displays(cx);
    let mut limits = Vec::new();
    if gpus.is_none() {
        limits.push("GPU inventory isn't available on this system.");
    }
    if displays.is_none() {
        limits.push("Display inventory isn't available in this session.");
    }
    json!({
        "operatingSystem": {
            "name": System::name(),
            "version": System::os_version(),
            "longVersion": System::long_os_version(),
            "kernel": System::kernel_version(),
            "family": std::env::consts::FAMILY,
            "architecture": std::env::consts::ARCH,
            "hostName": System::host_name(),
            "uptimeSeconds": System::uptime(),
        },
        "processor": {
            "model": cpu.map(|c| c.brand()).filter(|v| !v.is_empty()),
            "logicalCores": sys.cpus().len(),
            "physicalCores": System::physical_core_count(),
            "reportedFrequencyMhz": cpu.map(|c| c.frequency()),
        },
        "memory": {
            "totalBytes": sys.total_memory(),
            "usedBytes": sys.used_memory(),
            "availableBytes": sys.available_memory(),
            "swapTotalBytes": sys.total_swap(),
            "swapUsedBytes": sys.used_swap(),
        },
        "storage": disks,
        "networkInterfaces": nets,
        "gpuInventory": gpus,
        "displayInventory": displays,
        "limitations": limits,
    })
}

/// GPUs: Linux `/sys/class/drm/card*/device` (vendor/device ids, driver, VRAM)
/// with `lspci -mm` names when present; Windows `Win32_VideoController`;
/// macOS `system_profiler SPDisplaysDataType -json`.
pub fn gpus(cx: &ScanCx) -> Option<Vec<Value>> {
    match cx.os {
        "linux" => {
            let mut out = Vec::new();
            let lspci = cx.run_ok("lspci", &["-mm"]).unwrap_or_default();
            for e in std::fs::read_dir(cx.sys("/sys/class/drm")).ok()?.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if !n.starts_with("card") || n.contains('-') {
                    continue;
                }
                let dev = e.path().join("device");
                let rd = |f: &str| std::fs::read_to_string(dev.join(f)).ok().map(|s| s.trim().to_string());
                let driver = std::fs::read_link(dev.join("driver")).ok().and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()));
                let slot = std::fs::read_link(&dev).ok().and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string())).unwrap_or_default();
                let short = slot.split_once(':').map(|x| x.1).unwrap_or(&slot).to_string();
                let name = lspci.lines().find(|l| l.starts_with(&short)).map(|l| {
                    let f: Vec<&str> = l.split('"').collect();
                    format!("{} {}", f.get(3).unwrap_or(&""), f.get(5).unwrap_or(&"")).trim().to_string()
                });
                out.push(json!({
                    "name": name,
                    "vendorId": rd("vendor"),
                    "deviceId": rd("device"),
                    "driver": driver,
                    "memoryBytes": rd("mem_info_vram_total").and_then(|v| v.parse::<u64>().ok()),
                }));
            }
            (!out.is_empty()).then_some(out)
        }
        "windows" => {
            let s = "$o=Get-CimInstance Win32_VideoController|Select-Object Name,DriverVersion,AdapterRAM,VideoProcessor;ConvertTo-Json -InputObject @($o) -Compress";
            let v: Value = serde_json::from_str(control_sources::windows::ps(cx, "gpus", s).ok()?.trim_start_matches('\u{feff}')).ok()?;
            Some(v.as_array()?.iter().map(|g| json!({"name": g["Name"], "driver": g["DriverVersion"], "memoryBytes": g["AdapterRAM"]})).collect())
        }
        _ => {
            let v: Value = serde_json::from_str(&cx.run_ok("system_profiler", &["SPDisplaysDataType", "-json"]).ok()?).ok()?;
            Some(
                v["SPDisplaysDataType"]
                    .as_array()?
                    .iter()
                    .map(|g| json!({"name": g["sppci_model"], "cores": g["sppci_cores"], "vendor": g["spdisplays_vendor"]}))
                    .collect(),
            )
        }
    }
}

/// Displays: Hyprland `hyprctl monitors -j`; Windows `Screen.AllScreens`;
/// macOS `system_profiler` (same call as GPUs).
pub fn displays(cx: &ScanCx) -> Option<Vec<Value>> {
    match cx.os {
        "linux" => {
            let v: Value = serde_json::from_str(&cx.run_ok("hyprctl", &["monitors", "-j"]).ok()?).ok()?;
            Some(
                v.as_array()?
                    .iter()
                    .map(|m| json!({"name": m["name"], "model": format!("{} {}", m["make"].as_str().unwrap_or(""), m["model"].as_str().unwrap_or("")).trim(), "width": m["width"], "height": m["height"], "refreshHz": m["refreshRate"], "scale": m["scale"]}))
                    .collect(),
            )
        }
        "windows" => {
            let s = concat!(
                "Add-Type -AssemblyName System.Windows.Forms;",
                "$vc=@(Get-CimInstance Win32_VideoController|Where-Object{$_.CurrentHorizontalResolution -gt 0});",
                "$i=0;$o=[System.Windows.Forms.Screen]::AllScreens|ForEach-Object{",
                "$v=if($i -lt $vc.Count){$vc[$i]}else{$null};$i++;",
                "$w=if($v){[int]$v.CurrentHorizontalResolution}else{$_.Bounds.Width};",
                "$h=if($v){[int]$v.CurrentVerticalResolution}else{$_.Bounds.Height};",
                "$hz=if($v -and $v.CurrentRefreshRate -gt 0){[int]$v.CurrentRefreshRate}else{$null};",
                "$sc=if($_.Bounds.Width -gt 0 -and $w -gt 0){[Math]::Round($w/$_.Bounds.Width,2)}else{1.0};",
                "[pscustomobject]@{Name=$_.DeviceName;Width=$w;Height=$h;RefreshHz=$hz;Scale=$sc;Primary=$_.Primary}};",
                "ConvertTo-Json -InputObject @($o) -Compress"
            );
            let v: Value = serde_json::from_str(control_sources::windows::ps(cx, "displays", s).ok()?.trim_start_matches('\u{feff}')).ok()?;
            Some(
                v.as_array()?
                    .iter()
                    .map(|d| json!({"name": d["Name"], "width": d["Width"], "height": d["Height"], "refreshHz": d["RefreshHz"], "scale": d["Scale"], "primary": d["Primary"]}))
                    .collect(),
            )
        }
        _ => {
            let v: Value = serde_json::from_str(&cx.run_ok("system_profiler", &["SPDisplaysDataType", "-json"]).ok()?).ok()?;
            Some(
                v["SPDisplaysDataType"]
                    .as_array()?
                    .iter()
                    .flat_map(|g| g["spdisplays_ndrvs"].as_array().cloned().unwrap_or_default())
                    .map(|d| json!({"name": d["_name"], "resolution": d["_spdisplays_resolution"]}))
                    .collect(),
            )
        }
    }
}

/// "Copy diagnostics": the sysinfo JSON as indented text.
pub fn diagnostics(cx: &ScanCx) -> String {
    serde_json::to_string_pretty(&sysinfo(cx)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_sources::{http::FakeHttp, temp_root, FakeRunner};
    use std::sync::Arc;

    #[test]
    fn box_shape() {
        let root = temp_root("info");
        let cx = ScanCx::test("linux", &root, Arc::new(FakeRunner::new()), Arc::new(FakeHttp::default()));
        let v = sysinfo(&cx);
        for k in ["operatingSystem", "processor", "memory", "storage", "networkInterfaces", "gpuInventory", "displayInventory", "limitations"] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert!(v["memory"]["totalBytes"].as_u64().unwrap() > 0);
    }
}
