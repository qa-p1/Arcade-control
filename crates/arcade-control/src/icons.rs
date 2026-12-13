//! Real app icons (PLAN-10x "real icons everywhere"): each app's icon, resolved off the UI thread into one small PNG
//! in the cache's icons folder, shared by the list, the details pane and Control's search snapshot (Arcade Find).
//!
//! - Linux: the icon theme (the user's, what it inherits, hicolor, pixmaps), PNG or SVG.
//! - Windows: the icon resource of `DisplayIcon` or the app's .exe (or an .ico).
//! - macOS: the bundle's `CFBundleIconFile`, converted by `sips`.
//!
//! An icon is extracted once and reused while its source file is unchanged. Anything not found keeps the letter tile.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use control_core::icons::Source;
use control_core::model::App;

/// Every cached icon is this size: sharp on the 32 px rows at 2x, small for Find's rows.
pub const PX: u32 = 64;
/// Bumped when extraction gets better, so earlier misses (`.none`) are tried again.
const RECIPE: u32 = 2;

/// Resolves the icon of every app into `dir`. Returns app key -> PNG file; apps without one are left out.
pub fn resolve(apps: &[App], os: &str, dir: &Path) -> HashMap<String, PathBuf> {
    let sources: Vec<(&App, Source)> = apps.iter().filter_map(|a| control_core::icons::source_of(a, os).map(|s| (a, s))).collect();
    let named = named_files(&sources);
    let _ = std::fs::create_dir_all(dir);
    let mut out = HashMap::new();
    let mut keep: HashSet<String> = HashSet::new();
    for (app, src) in &sources {
        let src = match src {
            Source::Named(n) => match named.get(n) {
                Some(p) => Source::File(p.clone()),
                None => continue,
            },
            s => s.clone(),
        };
        let Some(stem) = cache_stem(&src) else { continue };
        let png = dir.join(format!("{stem}.png"));
        // A source that gave nothing is not tried again until it changes.
        let none = dir.join(format!("{stem}.none"));
        if none.exists() {
            keep.insert(format!("{stem}.none"));
            continue;
        }
        if !png.is_file() && !render(&src, &png) {
            let _ = std::fs::write(&none, b"");
            keep.insert(format!("{stem}.none"));
            continue;
        }
        keep.insert(format!("{stem}.png"));
        out.insert(app.key.clone(), png);
    }
    // Icons of apps that are gone, or whose source changed.
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if (n.ends_with(".png") || n.ends_with(".none")) && !keep.contains(&n) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    out
}

/// The window's textures for the cached icons, loaded for the rows that are drawn. A window's GPU context goes away
/// when it closes, so the window clears this each time it opens.
#[derive(Default)]
pub struct Textures {
    map: std::cell::RefCell<HashMap<PathBuf, Option<eframe::egui::TextureHandle>>>,
}

impl Textures {
    /// The texture for `key`'s icon, loading it on first use. None: no icon (the letter tile shows).
    pub fn get(&self, ctx: &eframe::egui::Context, icons: &HashMap<String, PathBuf>, key: &str) -> Option<eframe::egui::TextureId> {
        let path = icons.get(key)?;
        let mut map = self.map.borrow_mut();
        if let Some(t) = map.get(path) {
            return t.as_ref().map(|t| t.id());
        }
        // Bounded: the list draws a screenful at a time.
        if map.len() > 600 {
            map.clear();
        }
        let tex = image::open(path).ok().map(|i| i.into_rgba8()).map(|img| {
            let size = [img.width() as usize, img.height() as usize];
            let ci = eframe::egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            ctx.load_texture(format!("icon:{key}"), ci, eframe::egui::TextureOptions::LINEAR)
        });
        let id = tex.as_ref().map(|t| t.id());
        map.insert(path.clone(), tex);
        id
    }

    pub fn clear(&self) {
        self.map.borrow_mut().clear();
    }
}

/// The cache file's name for a source: its path, index, size and modification time, so an updated app gets a new icon.
fn cache_stem(src: &Source) -> Option<String> {
    let (path, index) = match src {
        Source::File(p) | Source::Bundle(p) => (p, 0),
        Source::Resource(p, i) => (p, *i),
        Source::Named(_) => return None,
    };
    let meta = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    index.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().hash(&mut h);
    PX.hash(&mut h);
    RECIPE.hash(&mut h);
    Some(format!("{:016x}", h.finish()))
}

fn render(src: &Source, out: &Path) -> bool {
    let img = match src {
        Source::File(p) => from_file(p),
        // Many installers point DisplayIcon at an exe that embeds no icon and ship an .ico beside it.
        #[cfg(windows)]
        Source::Resource(p, i) => win::extract(p, *i, PX).or_else(|| sibling_ico(p).and_then(|ico| win::extract(&ico, 0, PX))),
        #[cfg(target_os = "macos")]
        Source::Bundle(p) => return mac::convert(p, out),
        _ => None,
    };
    match img.map(fit).and_then(|i| encode(&i)) {
        Some(bytes) => control_core::files::write_atomic(out, &bytes).is_ok(),
        None => false,
    }
}

/// `<dir>/<stem>.ico`, else the only .ico in the exe's folder.
#[cfg(windows)]
fn sibling_ico(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let named = exe.with_extension("ico");
    if named.is_file() {
        return Some(named);
    }
    let icos: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ico")))
        .collect();
    (icos.len() == 1).then(|| icos[0].clone())
}

fn from_file(p: &Path) -> Option<image::RgbaImage> {
    let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "png" => image::open(p).ok().map(|i| i.into_rgba8()),
        #[cfg(target_os = "linux")]
        "svg" => svg(p),
        _ => None,
    }
}

/// Scales to fit `PX` (keeping the aspect ratio) and centres it on a transparent square.
fn fit(img: image::RgbaImage) -> image::RgbaImage {
    let (w, h) = img.dimensions();
    if w == PX && h == PX {
        return img;
    }
    if w == 0 || h == 0 {
        return image::RgbaImage::new(PX, PX);
    }
    let s = PX as f32 / w.max(h) as f32;
    let (nw, nh) = (((w as f32 * s).round() as u32).clamp(1, PX), ((h as f32 * s).round() as u32).clamp(1, PX));
    let scaled = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle);
    let mut out = image::RgbaImage::new(PX, PX);
    image::imageops::overlay(&mut out, &scaled, i64::from((PX - nw) / 2), i64::from((PX - nh) / 2));
    out
}

fn encode(img: &image::RgbaImage) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png).ok()?;
    Some(buf)
}

/// Linux: the theme files for the named icons, read in one walk per theme folder.
#[cfg(target_os = "linux")]
fn named_files(sources: &[(&App, Source)]) -> HashMap<String, PathBuf> {
    let names: HashSet<String> = sources
        .iter()
        .filter_map(|(_, s)| match s {
            Source::Named(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    if names.is_empty() {
        return HashMap::new();
    }
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = env("HOME").unwrap_or_else(|| PathBuf::from("/"));
    let data_home = env("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
    let config_home = env("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    let data_dirs: Vec<PathBuf> = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into())
        .split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect();
    let theme = control_core::icons::Theme::discover(&home, &data_home, &data_dirs, &config_home);
    control_core::icons::lookup(&names, &theme, PX)
}

#[cfg(not(target_os = "linux"))]
fn named_files(_: &[(&App, Source)]) -> HashMap<String, PathBuf> {
    HashMap::new()
}

#[cfg(target_os = "linux")]
fn svg(p: &Path) -> Option<image::RgbaImage> {
    use resvg::tiny_skia::{Pixmap, Transform};
    let data = std::fs::read(p).ok()?;
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size();
    let s = PX as f32 / size.width().max(size.height()).max(1.0);
    let (w, h) = (size.width() * s, size.height() * s);
    let mut pm = Pixmap::new(PX, PX)?;
    resvg::render(&tree, Transform::from_scale(s, s).post_translate((PX as f32 - w) / 2.0, (PX as f32 - h) / 2.0), &mut pm.as_mut());
    let mut rgba = Vec::with_capacity(pm.data().len());
    for px in pm.pixels() {
        let c = px.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    image::RgbaImage::from_raw(PX, PX, rgba)
}

#[cfg(windows)]
mod win {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, PrivateExtractIconsW, HICON, ICONINFO};

    /// The icon at `index` (a resource id when negative) of an .exe, .dll or .ico, at `px`.
    pub fn extract(path: &Path, index: i32, px: u32) -> Option<image::RgbaImage> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut icon: HICON = std::ptr::null_mut();
        let mut id = 0u32;
        // SAFETY: `wide` is NUL-terminated and outlives the call; one icon slot is passed for one icon.
        let n = unsafe { PrivateExtractIconsW(wide.as_ptr(), index, px as i32, px as i32, &mut icon, &mut id, 1, 0) };
        if n == 0 || n == u32::MAX || icon.is_null() {
            return None;
        }
        // SAFETY: `icon` is a valid icon this function owns; it is destroyed once read.
        let img = unsafe { pixels(icon) };
        unsafe { DestroyIcon(icon) };
        img
    }

    /// The icon's colour bitmap as straight RGBA (its mask applied when the bitmap has no alpha).
    unsafe fn pixels(icon: HICON) -> Option<image::RgbaImage> {
        let mut info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon, &mut info) == 0 {
            return None;
        }
        let read = || -> Option<image::RgbaImage> {
            if info.hbmColor.is_null() {
                return None; // monochrome
            }
            let mut bm: BITMAP = std::mem::zeroed();
            if GetObjectW(info.hbmColor, std::mem::size_of::<BITMAP>() as i32, (&mut bm as *mut BITMAP).cast()) == 0 {
                return None;
            }
            let (w, h) = (bm.bmWidth, bm.bmHeight);
            if w <= 0 || h <= 0 || w > 1024 || h > 1024 {
                return None;
            }
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h; // top-down
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            let len = (w * h * 4) as usize;
            let mut buf = vec![0u8; len];
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let lines = GetDIBits(dc, info.hbmColor, 0, h as u32, buf.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
            if lines != 0 && !buf.chunks_exact(4).any(|p| p[3] != 0) && !info.hbmMask.is_null() {
                // An old icon without alpha: the AND mask says what is transparent (white = transparent).
                let mut mask = vec![0u8; len];
                let mut mi = bi;
                if GetDIBits(dc, info.hbmMask, 0, h as u32, mask.as_mut_ptr().cast(), &mut mi, DIB_RGB_COLORS) != 0 {
                    for (p, m) in buf.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                        p[3] = if m[0] == 0 { 255 } else { 0 };
                    }
                }
            }
            DeleteDC(dc);
            if lines == 0 {
                return None;
            }
            for p in buf.chunks_exact_mut(4) {
                p.swap(0, 2); // BGRA -> RGBA
            }
            image::RgbaImage::from_raw(w as u32, h as u32, buf)
        };
        let img = read();
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask);
        }
        img
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::path::Path;
    use std::process::Stdio;

    use arcade_link::process::command;

    /// The bundle's icon (`CFBundleIconFile`, else `AppIcon`) as a PNG at most `PX` wide, by `sips`.
    pub fn convert(bundle: &Path, out: &Path) -> bool {
        let named = command("/usr/bin/defaults")
            .arg("read")
            .arg(bundle.join("Contents/Info"))
            .arg("CFBundleIconFile")
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "AppIcon".into());
        let mut icns = bundle.join("Contents/Resources").join(&named);
        if icns.extension().is_none() {
            icns.set_extension("icns");
        }
        if !icns.is_file() {
            return false;
        }
        let tmp = out.with_extension("tmp.png");
        let ok = command("/usr/bin/sips")
            .args(["-s", "format", "png", "-Z", &super::PX.to_string()])
            .arg(&icns)
            .arg("--out")
            .arg(&tmp)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        ok && std::fs::rename(&tmp, out).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_core::model::{Kind, Record, SourceId};

    fn app(source: SourceId, id: &str, icon: Option<&str>) -> App {
        let mut r = Record::new(source, id, id);
        r.icon = icon.map(String::from);
        App { key: r.key(), name: id.into(), description: String::new(), kind: Kind::App, records: vec![r], protected: false }
    }

    #[test]
    fn png_files_are_fitted_cached_and_pruned() {
        let dir = std::env::temp_dir().join(format!("control-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("wide.png");
        image::RgbaImage::from_pixel(128, 32, image::Rgba([200, 10, 10, 255])).save(&src).unwrap();
        let cache = dir.join("cache");
        let os = if cfg!(windows) { "windows" } else { "linux" };
        let a = app(SourceId::Manual, "wide", Some(src.to_str().unwrap()));
        let got = resolve(std::slice::from_ref(&a), os, &cache);
        let png = got.get(&a.key).expect("an icon");
        let img = image::open(png).unwrap().into_rgba8();
        assert_eq!(img.dimensions(), (PX, PX));
        assert_eq!(img.get_pixel(PX / 2, PX / 2)[0], 200, "scaled into the middle");
        assert_eq!(img.get_pixel(PX / 2, 0)[3], 0, "letterboxed with transparency");
        // Reused while unchanged; gone with the app.
        let again = resolve(std::slice::from_ref(&a), os, &cache);
        assert_eq!(again.get(&a.key), Some(png));
        assert!(resolve(&[], os, &cache).is_empty());
        assert!(!png.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_broken_icon_keeps_the_letter_tile() {
        let dir = std::env::temp_dir().join(format!("control-icons-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.png");
        std::fs::write(&bad, b"not a png").unwrap();
        let os = if cfg!(windows) { "windows" } else { "linux" };
        let apps = [app(SourceId::Manual, "bad", Some(bad.to_str().unwrap())), app(SourceId::Manual, "gone", Some("/nowhere/gone.png"))];
        assert!(resolve(&apps, os, &dir.join("cache")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_extracts_an_exe_icon() {
        let exe = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join("explorer.exe");
        let img = win::extract(&exe, 0, PX).expect("explorer.exe has an icon");
        assert_eq!(img.dimensions(), (PX, PX));
        assert!(img.pixels().any(|p| p[3] > 0));
    }
}
