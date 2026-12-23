//! Lista programas clássicos (chaves Uninstall) e apps da Store.
use crate::media::{self, icon_location, local_path};
use crate::sys;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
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

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub enum Source {
    #[default]
    Win32,
    Msi,
    Store,
}

#[derive(Clone, Debug, Default, Serialize)]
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
    /// `DisplayIcon` ou logotipo do pacote.
    pub icon: String,
    /// Tamanho declarado pelo instalador.
    pub size_kb: Option<u64>,
    /// "32 bits", "64 bits", "ARM64" ou vazio quando não se sabe.
    pub platform: String,
    pub website: String,
    pub comment: String,
    /// AAAA-MM-DD.
    pub install_date: String,
    /// A data foi deduzida (última alteração da chave ou criação da pasta).
    pub date_estimated: bool,
    /// Parte do Windows marcada como não removível (`NoRemove` num produto da Microsoft).
    pub protected: bool,
}

impl App {
    /// Vale para tudo que desinstala ou apaga o programa: janela e agentes.
    pub fn ensure_removable(&self) -> Result<(), String> {
        if self.is_this_app() {
            return Err("Desinstale o TraceWipe pelas Configurações do Windows.".into());
        }
        if self.protected {
            return Err(format!("{} é protegido pelo Windows e não pode ser removido por aqui.", self.name));
        }
        Ok(())
    }

    pub fn still_installed(&self) -> bool {
        match &self.key {
            Some(k) => k.exists(),
            None => store_apps().is_ok_and(|apps| apps.iter().any(|a| a.id == self.id)),
        }
    }
}

/// Campos pelos quais se pode buscar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    All,
    Name,
    Publisher,
    Version,
    Platform,
    Date,
    Website,
    Comment,
}

impl Field {
    pub const ALL: [Field; 8] = [
        Field::All,
        Field::Name,
        Field::Publisher,
        Field::Version,
        Field::Platform,
        Field::Date,
        Field::Website,
        Field::Comment,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Field::All => "Todos os campos",
            Field::Name => "Nome",
            Field::Publisher => "Empresa",
            Field::Version => "Versão",
            Field::Platform => "Plataforma",
            Field::Date => "Data de instalação",
            Field::Website => "Site",
            Field::Comment => "Comentário",
        }
    }
}

/// Identificador fixo do instalador (`installer/tracewipe.iss`).
pub const APP_ID: &str = "{8F1C6B2E-4A57-4E0B-9C3D-7A2B5E91D4C6}";

impl App {
    /// A própria instalação do TraceWipe, que não se desinstala por dentro.
    pub fn is_this_app(&self) -> bool {
        let own = format!("{APP_ID}_is1");
        self.key.as_ref().is_some_and(|k| k.path.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case(&own)))
    }

    /// Data como se lê aqui: DD/MM/AAAA.
    pub fn date_br(&self) -> String {
        br_date(&self.install_date)
    }

    pub fn matches(&self, field: Field, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        let has = |text: &str| text.to_lowercase().contains(&query);
        match field {
            Field::All => Field::ALL[1..].iter().any(|f| self.matches(*f, &query)),
            Field::Name => has(&self.name),
            Field::Publisher => has(&self.publisher),
            Field::Version => has(&self.version),
            Field::Platform => has(&self.platform),
            Field::Date => has(&self.date_br()),
            Field::Website => has(&self.website),
            Field::Comment => has(&self.comment),
        }
    }
}

/// `AAAA-MM-DD` como se lê aqui; vazio se não for uma data.
pub fn br_date(iso: &str) -> String {
    match iso.split('-').collect::<Vec<_>>()[..] {
        [y, m, d] => format!("{d}/{m}/{y}"),
        _ => String::new(),
    }
}

fn parse_date(text: &str) -> Option<String> {
    let t = text.trim();
    if t.len() != 8 || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (y, m, d): (u16, u8, u8) = (t[..4].parse().ok()?, t[4..6].parse().ok()?, t[6..].parse().ok()?);
    ((1990..=2100).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d))
        .then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// Data civil (UTC) de um instante, pelo algoritmo de Howard Hinnant.
pub fn date_of(time: SystemTime) -> Option<String> {
    let z = i64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_secs() / 86_400).ok()? + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Executável principal: o do ícone ou o que tem o nome do programa. Desinstaladores não
/// contam, porque muitos são de 32 bits mesmo em programas de 64.
fn main_exe(name: &str, icon: &str, location: Option<&Path>) -> Option<PathBuf> {
    let usable = |p: &Path| {
        let file = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        file.ends_with(".exe") && !file.contains("unins") && !file.contains("setup")
    };
    if let Some((path, _)) = icon_location(icon).filter(|(p, _)| usable(p) && p.is_file()) {
        return Some(path);
    }
    let dir = local_path(&location?.to_string_lossy())?;
    let wanted = crate::scan::simplify(name);
    crate::scan::children(&dir).into_iter().find(|p| {
        usable(p) && crate::scan::simplify(&p.file_stem().unwrap_or_default().to_string_lossy()) == wanted
    })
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
            let location = Some(unquote(&location)).filter(|s| !s.is_empty()).map(PathBuf::from);
            let icon = get("DisplayIcon");
            let platform = main_exe(&display, &icon, location.as_deref())
                .and_then(|exe| media::pe_platform(&exe))
                // Só a visão do registro: é um indício, marcado com "~".
                .unwrap_or(match (hive, wow32) {
                    (Hive::Hklm, true) => "~32 bits",
                    (Hive::Hklm, false) => "~64 bits",
                    (Hive::Hkcu, _) => "",
                });
            let declared = parse_date(&get("InstallDate"));
            let date_estimated = declared.is_none();
            let install_date = declared
                .or_else(|| {
                    let t = k.query_info().ok()?.get_last_write_time_system();
                    parse_date(&format!("{:04}{:02}{:02}", t.wYear, t.wMonth, t.wDay))
                })
                .unwrap_or_default();
            let website = ["URLInfoAbout", "HelpLink", "URLUpdateInfo"]
                .iter()
                .map(|v| get(v))
                .find(|v| !v.trim().is_empty())
                .unwrap_or_default();
            apps.push(App {
                id,
                name: display.trim().to_string(),
                publisher: get("Publisher"),
                version: get("DisplayVersion"),
                source: if msi { Source::Msi } else { Source::Win32 },
                location,
                icon,
                size_kb: k.get_value::<u32, _>("EstimatedSize").ok().filter(|&s| s > 0).map(u64::from),
                platform: platform.into(),
                website: website.trim().into(),
                comment: get("Comments").trim().into(),
                install_date,
                date_estimated,
                // Cada instalador grava o próprio `NoRemove`: só nos da Microsoft ele bloqueia,
                // senão programas de terceiros ficariam sem como sair.
                protected: key.path.ends_with(&format!("{APP_ID}_is1"))
                    || (k.get_value::<u32, _>("NoRemove").unwrap_or(0) == 1
                        && get("Publisher") == "Microsoft Corporation"),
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
    architecture: Option<String>,
    /// Nome que aparece no menu Iniciar.
    start_name: Option<String>,
}

/// Conteúdo do primeiro `<tag>` do manifesto, ignorando referências `ms-resource:`.
fn xml_text(xml: &str, tag: &str) -> Option<String> {
    let start = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = start + xml[start..].find("</")?;
    let text = xml[start..end].trim().replace("&amp;", "&");
    (!text.is_empty() && !text.starts_with("ms-resource:")).then_some(text)
}

/// O manifesto cita `Logo.png`, mas em disco costuma haver só `Logo.scale-200.png`.
fn logo_file(dir: &Path, relative: &str) -> Option<PathBuf> {
    let declared = dir.join(relative);
    if declared.is_file() {
        return Some(declared);
    }
    let stem = format!("{}.", declared.file_stem()?.to_string_lossy().to_lowercase());
    let mut variants: Vec<PathBuf> = crate::scan::children(declared.parent()?)
        .into_iter()
        .filter(|p| {
            let file = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            file.starts_with(&stem) && file.ends_with(".png") && !file.contains("contrast")
        })
        .collect();
    variants.sort();
    variants.into_iter().next()
}

fn store_app(a: Appx) -> App {
    let location = a.install_location.map(PathBuf::from);
    let manifest = location
        .as_ref()
        .and_then(|l| std::fs::read_to_string(l.join("AppxManifest.xml")).ok())
        .unwrap_or_default();
    let icon = location
        .as_deref()
        .zip(xml_text(&manifest, "Logo"))
        .and_then(|(dir, logo)| logo_file(dir, &logo))
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let certificate = a.publisher.unwrap_or_default();
    let common_name = certificate.split(',').next().unwrap_or("").trim_start_matches("CN=");
    let platform = match a.architecture.as_deref() {
        Some("X86") => "32 bits",
        Some("X64") => "64 bits",
        Some("Arm64") => "ARM64",
        _ => "",
    };
    App {
        id: format!("store:{}", a.package_full_name),
        name: a.start_name.or_else(|| xml_text(&manifest, "DisplayName")).unwrap_or(a.name),
        publisher: xml_text(&manifest, "PublisherDisplayName").unwrap_or_else(|| common_name.to_string()),
        version: a.version,
        source: Source::Store,
        install_date: location
            .as_ref()
            .and_then(|l| date_of(l.metadata().ok()?.created().ok()?))
            .unwrap_or_default(),
        date_estimated: true,
        comment: xml_text(&manifest, "Description").unwrap_or_default(),
        platform: platform.into(),
        icon,
        location,
        package: a.package_full_name,
        family: a.package_family_name,
        ..App::default()
    }
}

pub fn store_apps() -> Result<Vec<App>, String> {
    let json = sys::powershell(
        "$start=@{};Get-StartApps | ForEach-Object { $start[($_.AppID -split '!')[0]]=$_.Name };\
         ConvertTo-Json -Compress @(Get-AppxPackage | Where-Object { -not $_.IsFramework -and -not $_.NonRemovable \
         -and $_.SignatureKind -ne 'System' } | Select-Object Name,PackageFullName,PackageFamilyName,Publisher,Version,InstallLocation,\
         @{n='Architecture';e={[string]$_.Architecture}},@{n='StartName';e={$start[$_.PackageFamilyName]}})",
    )?;
    let list: Vec<Appx> = serde_json::from_str(json.trim()).map_err(|e| e.to_string())?;
    Ok(list.into_iter().map(store_app).collect())
}

/// Alguns programas protegidos, como o Edge, também registram um pacote. Fica só a entrada
/// protegida: pelo pacote daria para remover o que o Windows não deixa.
fn add_store(apps: &mut Vec<App>, store: Vec<App>) {
    let twin = |a: &App, b: &App| a.protected && a.name == b.name && a.publisher == b.publisher;
    let new: Vec<App> = store.into_iter().filter(|s| !apps.iter().any(|c| twin(c, s))).collect();
    apps.extend(new);
}

/// Todos os apps, em ordem alfabética, e o aviso caso a Store não possa ser consultada.
pub fn all_apps() -> (Vec<App>, Option<String>) {
    let mut apps = classic_apps();
    let warning = match store_apps() {
        Ok(store) => {
            add_store(&mut apps, store);
            None
        }
        Err(e) => Some(format!("Apps da Store não listados: {e}")),
    };
    apps.sort_by_key(|a| a.name.to_lowercase());
    (apps, warning)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dates() {
        assert_eq!(parse_date("20261222").as_deref(), Some("2026-12-22"));
        assert!(parse_date("22/12/2026").is_none());
        assert!(parse_date("20261399").is_none());
        let day = std::time::Duration::from_secs(86_400);
        assert_eq!(date_of(UNIX_EPOCH).as_deref(), Some("1970-01-01"));
        assert_eq!(date_of(UNIX_EPOCH + day * 11_016).as_deref(), Some("2000-02-29"));
    }

    #[test]
    fn searches_by_field() {
        let app = App {
            name: "Editor".into(),
            publisher: "Empresa".into(),
            install_date: "2026-12-22".into(),
            ..App::default()
        };
        assert!(app.matches(Field::All, "empre"));
        assert!(app.matches(Field::Date, "22/12"));
        assert!(!app.matches(Field::Name, "empresa"));
        assert!(app.matches(Field::Name, "  "));
    }

    #[test]
    fn never_removes_its_own_installation() {
        let key = |name: &str| Some(RegPath::new(Hive::Hklm, false, format!(r"{UNINSTALL}\{name}")));
        let own = App { key: key(&format!("{APP_ID}_is1")), ..App::default() };
        assert!(own.ensure_removable().is_err());
        assert!(App { key: key("Outro"), ..App::default() }.ensure_removable().is_ok());
    }

    #[test]
    fn protected_app_hides_its_store_twin() {
        let app = |name: &str, protected| App { name: name.into(), protected, ..App::default() };
        let mut apps = vec![app("Edge", true), app("Outro", false)];
        add_store(&mut apps, vec![app("Edge", false), app("Outro", false)]);
        assert_eq!(apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Edge", "Outro", "Outro"]);
        assert!(apps[0].ensure_removable().is_err() && apps[1].ensure_removable().is_ok());
    }
}
