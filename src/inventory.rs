//! Lista programas clássicos (chaves Uninstall) e apps da Store.
use crate::sys;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use winreg::RegKey;
use winreg::enums::*;

pub const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hive {
    Hklm,
    Hkcu,
}

/// Chave do registro, com a visão 32/64 bits preservada.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegPath {
    pub hive: Hive,
    pub wow32: bool,
    pub path: String,
}

impl RegPath {
    pub fn new(hive: Hive, wow32: bool, path: impl Into<String>) -> Self {
        Self { hive, wow32, path: path.into() }
    }

    pub fn flags(&self) -> u32 {
        if self.wow32 { KEY_WOW64_32KEY } else { KEY_WOW64_64KEY }
    }

    pub fn root(&self) -> RegKey {
        RegKey::predef(match self.hive {
            Hive::Hklm => HKEY_LOCAL_MACHINE,
            Hive::Hkcu => HKEY_CURRENT_USER,
        })
    }

    pub fn open(&self, access: u32) -> std::io::Result<RegKey> {
        self.root().open_subkey_with_flags(&self.path, access | self.flags())
    }

    pub fn child(&self, name: &str) -> Self {
        Self::new(self.hive, self.wow32, format!(r"{}\{name}", self.path))
    }

    pub fn subkeys(&self) -> Vec<String> {
        self.open(KEY_READ)
            .map(|k| k.enum_keys().filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn string(&self, name: &str) -> String {
        self.open(KEY_READ)
            .and_then(|k| k.get_value::<String, _>(name))
            .unwrap_or_default()
    }

    pub fn exists(&self) -> bool {
        self.open(KEY_READ).is_ok()
    }
}

impl std::fmt::Display for RegPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hive = match self.hive {
            Hive::Hklm => "HKLM",
            Hive::Hkcu => "HKCU",
        };
        let view = if self.wow32 { " (32 bits)" } else { "" };
        write!(f, r"{hive}\{}{view}", self.path)
    }
}

/// As três visões onde o Windows guarda software: máquina 64, máquina 32 e usuário.
pub fn views() -> [(Hive, bool); 3] {
    [(Hive::Hklm, false), (Hive::Hklm, true), (Hive::Hkcu, false)]
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Source {
    Win32,
    Msi,
    Store,
}

#[derive(Clone, Debug, Serialize)]
pub struct App {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub source: Source,
    pub location: Option<PathBuf>,
    pub uninstall_command: String,
    /// Chave Uninstall (clássicos).
    pub key: Option<RegPath>,
    /// Nome completo e família do pacote (Store).
    pub package: String,
    pub family: String,
}

impl App {
    pub fn still_installed(&self) -> bool {
        match &self.key {
            Some(k) => k.exists(),
            None => store_apps().is_ok_and(|apps| apps.iter().any(|a| a.id == self.id)),
        }
    }
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches('"').trim_end_matches('\\')
}

pub fn classic_apps() -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    for (hive, wow32) in views() {
        let base = RegPath::new(hive, wow32, UNINSTALL);
        for name in base.subkeys() {
            let key = base.child(&name);
            let Ok(k) = key.open(KEY_READ) else { continue };
            let get = |v: &str| k.get_value::<String, _>(v).unwrap_or_default();
            let display = get("DisplayName");
            let hidden = k.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1
                || !get("ParentKeyName").is_empty();
            if display.trim().is_empty() || hidden {
                continue;
            }
            let msi = k.get_value::<u32, _>("WindowsInstaller").unwrap_or(0) == 1;
            let location = get("InstallLocation");
            let id = format!("{key}");
            apps.push(App {
                id,
                name: display.trim().to_string(),
                publisher: get("Publisher"),
                version: get("DisplayVersion"),
                source: if msi { Source::Msi } else { Source::Win32 },
                location: Some(unquote(&location)).filter(|s| !s.is_empty()).map(PathBuf::from),
                uninstall_command: get("UninstallString"),
                key: Some(key),
                package: String::new(),
                family: String::new(),
            });
        }
    }
    apps
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Appx {
    name: String,
    package_full_name: String,
    package_family_name: String,
    publisher: Option<String>,
    version: String,
    install_location: Option<String>,
}

pub fn store_apps() -> Result<Vec<App>, String> {
    let json = sys::powershell(
        "ConvertTo-Json -Compress @(Get-AppxPackage | Where-Object { -not $_.IsFramework -and -not $_.NonRemovable \
         -and $_.SignatureKind -ne 'System' } | Select-Object Name,PackageFullName,PackageFamilyName,Publisher,Version,InstallLocation)",
    )?;
    let list: Vec<Appx> = serde_json::from_str(json.trim()).map_err(|e| e.to_string())?;
    Ok(list
        .into_iter()
        .map(|a| App {
            id: format!("store:{}", a.package_full_name),
            name: a.name,
            publisher: a.publisher.unwrap_or_default(),
            version: a.version,
            source: Source::Store,
            location: a.install_location.map(PathBuf::from),
            uninstall_command: String::new(),
            key: None,
            package: a.package_full_name,
            family: a.package_family_name,
        })
        .collect())
}

/// Todos os apps, em ordem alfabética, e o aviso caso a Store não possa ser consultada.
pub fn all_apps() -> (Vec<App>, Option<String>) {
    let mut apps = classic_apps();
    let warning = match store_apps() {
        Ok(store) => {
            apps.extend(store);
            None
        }
        Err(e) => Some(format!("Apps da Store não listados: {e}")),
    };
    apps.sort_by_key(|a| a.name.to_lowercase());
    (apps, warning)
}
