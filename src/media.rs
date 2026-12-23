//! Ícones dos programas, arquitetura de executáveis e tamanho de pastas.
use crate::protect::is_reparse;
use crate::sys::{self, env_path};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// Expande `%VAR%` e recusa caminhos de rede, que travariam a lista.
pub fn local_path(raw: &str) -> Option<PathBuf> {
    let mut text = raw.trim().trim_matches('"').to_string();
    if let Some(rest) = text.strip_prefix('%')
        && let Some((var, tail)) = rest.split_once('%')
        && let Some(value) = env_path(var)
    {
        text = format!("{}{tail}", value.display());
    }
    let drive = text.as_bytes().get(1) == Some(&b':');
    drive.then(|| PathBuf::from(text))
}

/// Interpreta `DisplayIcon`: `caminho`, `"caminho",índice` ou `caminho,-índice`.
pub fn icon_location(raw: &str) -> Option<(PathBuf, i32)> {
    let raw = raw.trim();
    let (path, index) = raw
        .rsplit_once(',')
        .and_then(|(p, i)| Some((p, i.trim().parse().ok()?)))
        .unwrap_or((raw, 0));
    Some((local_path(path)?, index))
}

/// Plataforma lida do cabeçalho PE.
pub fn pe_platform(exe: &Path) -> Option<&'static str> {
    let mut file = fs::File::open(exe).ok()?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    file.seek(SeekFrom::Start(u32::from_le_bytes(dos[60..64].try_into().ok()?).into())).ok()?;
    let mut pe = [0u8; 6];
    file.read_exact(&mut pe).ok()?;
    match (&pe[..4], u16::from_le_bytes([pe[4], pe[5]])) {
        (b"PE\0\0", 0x014c) => Some("32 bits"),
        (b"PE\0\0", 0x8664) => Some("64 bits"),
        (b"PE\0\0", 0xaa64) => Some("ARM64"),
        _ => None,
    }
}

/// Tamanho em KB, sem seguir junctions.
pub fn dir_size_kb(dir: &Path) -> u64 {
    fn bytes(dir: &Path) -> u64 {
        fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| match entry.metadata() {
                _ if is_reparse(&entry.path()) => 0,
                Ok(m) if m.is_dir() => bytes(&entry.path()),
                Ok(m) => m.len(),
                Err(_) => 0,
            })
            .sum()
    }
    bytes(dir) / 1024
}

/// Tamanho de um arquivo ou pasta; o que ocupa algum byte conta ao menos 1 KB.
pub fn path_size_kb(path: &Path) -> u64 {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => m.len().div_ceil(1024),
        _ => dir_size_kb(path),
    }
}

pub struct Icon {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Ícone de um .exe, .dll, .ico ou .png.
pub fn load_icon(path: &Path, index: i32) -> Option<Icon> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        let image = image::open(path).ok()?.to_rgba8();
        let small = image::imageops::resize(&image, 32, 32, image::imageops::FilterType::Triangle);
        return Some(Icon { width: 32, height: 32, rgba: small.into_raw() });
    }
    if !path.is_file() {
        return None;
    }
    let name = sys::wide(path);
    let mut handle: HICON = std::ptr::null_mut();
    let found = unsafe { ExtractIconExW(name.as_ptr(), index, &mut handle, std::ptr::null_mut(), 1) };
    if found == 0 || handle.is_null() {
        return None;
    }
    let icon = unsafe { pixels(handle) };
    unsafe { DestroyIcon(handle) };
    icon
}

/// Lê um bitmap do ícone como BGRA de cima para baixo.
unsafe fn bits(dc: HDC, bitmap: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut data = vec![0u8; (width * height * 4) as usize];
    let lines = unsafe { GetDIBits(dc, bitmap, 0, height as u32, data.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS) };
    (lines == height).then_some(data)
}

unsafe fn pixels(handle: HICON) -> Option<Icon> {
    let mut info: ICONINFO = unsafe { std::mem::zeroed() };
    if unsafe { GetIconInfo(handle, &mut info) } == 0 {
        return None;
    }
    let mut size: BITMAP = unsafe { std::mem::zeroed() };
    let got = unsafe {
        GetObjectW(info.hbmColor, std::mem::size_of::<BITMAP>() as i32, (&raw mut size).cast())
    };
    let (w, h) = (size.bmWidth, size.bmHeight);
    let mut result = None;
    if got != 0 && (1..=256).contains(&w) && (1..=256).contains(&h) {
        let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
        if let Some(mut rgba) = unsafe { bits(dc, info.hbmColor, w, h) } {
            // Ícones antigos não têm canal alfa: a transparência vem da máscara.
            if rgba.chunks(4).all(|p| p[3] == 0) {
                let mask = unsafe { bits(dc, info.hbmMask, w, h) };
                for (i, p) in rgba.chunks_mut(4).enumerate() {
                    p[3] = if mask.as_ref().is_some_and(|m| m[i * 4] != 0) { 0 } else { 255 };
                }
            }
            for p in rgba.chunks_mut(4) {
                p.swap(0, 2);
            }
            result = Some(Icon { width: w as usize, height: h as usize, rgba });
        }
        unsafe { DeleteDC(dc) };
    }
    unsafe {
        DeleteObject(info.hbmColor);
        DeleteObject(info.hbmMask);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_display_icon() {
        let at = |s| icon_location(s).unwrap();
        assert_eq!(at(r#""C:\a b\x.exe",0"#), (r"C:\a b\x.exe".into(), 0));
        assert_eq!(at(r"C:\x.dll,-101"), (r"C:\x.dll".into(), -101));
        assert_eq!(at(r"C:\x.ico"), (r"C:\x.ico".into(), 0));
        assert!(at(r"%SystemRoot%\x.exe").0.starts_with(sys::windir()));
        assert!(icon_location(r"\\servidor\x.exe").is_none());
    }

    #[test]
    fn reads_platform_and_icon_of_a_system_exe() {
        let exe = sys::windir().join(r"System32\notepad.exe");
        assert!(pe_platform(&exe).is_some());
        let icon = load_icon(&exe, 0).unwrap();
        assert_eq!(icon.rgba.len(), icon.width * icon.height * 4);
        assert!(icon.rgba.chunks(4).any(|p| p[3] > 0));
    }
}
