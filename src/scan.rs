//! Procura resíduos de um programa. Só lê; cada achado leva a evidência e a confiança.
use crate::inventory::{App, Hive, RegPath, Source, UNINSTALL, views};
use crate::protect::{self, is_within, norm};
use crate::remove::Target;
use crate::sys::{env_path, windir};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize)]
pub enum Confidence {
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug)]
pub struct Residue {
    pub target: Target,
    pub evidence: String,
    pub confidence: Confidence,
    /// Pode conter configurações, saves ou projetos da pessoa.
    pub user_data: bool,
    /// Pode ser trabalho da pessoa ou algo compartilhado, e não sobra do programa.
    pub keep: bool,
}

/// O que se perde se o item for removido por engano.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub enum Risk {
    Low,
    Medium,
    /// Categoria "Preservar".
    High,
}

impl Residue {
    pub fn risk(&self) -> Risk {
        if self.keep {
            Risk::High
        } else if self.confidence == Confidence::High && !self.user_data {
            Risk::Low
        } else {
            Risk::Medium
        }
    }

    pub fn preselected(&self) -> bool {
        self.risk() == Risk::Low
    }
}

const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
const APP_PATHS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";

/// Nome comparável: sem versão, arquitetura, parênteses e pontuação.
pub fn simplify(name: &str) -> String {
    let mut depth = 0;
    let flat: String = name
        .chars()
        .filter(|&c| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => return depth == 0,
            }
            false
        })
        .collect();
    flat.to_lowercase()
        .split([' ', '_'])
        .filter(|w| {
            let version = w.trim_start_matches('v');
            let numbers = !version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.');
            let is_version = numbers && (version.contains('.') || version.len() < w.len());
            !is_version && !["-", "x64", "x86", "64-bit", "32-bit", "bit", "version"].contains(w)
        })
        .flat_map(|w| w.chars().filter(|c| c.is_alphanumeric()))
        .collect()
}

fn vendor(publisher: &str) -> String {
    let words: Vec<&str> = publisher
        .split([' ', ','])
        .filter(|w| !["inc", "inc.", "llc", "ltd", "ltd.", "corporation", "corp", "corp.", "gmbh", "ltda", "s.a.", ""]
            .contains(&w.to_lowercase().as_str()))
        .collect();
    simplify(&words.join(" "))
}

/// Pasta de instalação confiável: a declarada ou a do ícone/desinstalador. Nunca uma genérica.
pub fn location(app: &App, others: &[App]) -> Option<(PathBuf, Confidence)> {
    let safe = |p: &Path| p.is_dir() && protect::check_path(p, others).is_ok();
    if let Some(p) = app.location.as_deref().filter(|p| safe(p)) {
        return Some((p.to_path_buf(), Confidence::High));
    }
    let icon = app.key.as_ref()?.string("DisplayIcon");
    let exe = crate::media::icon_location(&icon)?.0;
    let dir = exe.parent()?;
    safe(dir).then(|| (dir.to_path_buf(), Confidence::Medium))
}

/// Verdadeiro se o texto (linha de comando, XML, bytes de atalho) cita algo dentro da pasta.
pub fn mentions(text: &str, dir: &Path) -> bool {
    let needle = format!(r"{}\", norm(dir));
    text.to_lowercase().replace('/', r"\").contains(&needle)
}

/// Um .lnk guarda o destino em ANSI ou UTF-16; procura o caminho nas duas formas.
pub fn shortcut_mentions(lnk: &Path, dir: &Path) -> bool {
    let Ok(bytes) = fs::read(lnk) else { return false };
    let ansi = String::from_utf8_lossy(&bytes);
    let wide = |b: &[u8]| {
        String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())
    };
    let needle = norm(dir);
    [ansi.into_owned(), wide(&bytes), wide(bytes.get(1..).unwrap_or_default())]
        .iter()
        .any(|t| t.to_lowercase().replace('/', r"\").contains(&needle))
}

pub fn shortcut_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for (var, sub) in [
        ("ProgramData", r"Microsoft\Windows\Start Menu\Programs"),
        ("APPDATA", r"Microsoft\Windows\Start Menu\Programs"),
        ("PUBLIC", "Desktop"),
        ("USERPROFILE", "Desktop"),
    ] {
        if let Some(base) = env_path(var) {
            dirs.push(base.join(sub));
        }
    }
    dirs
}

pub fn children(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Serviços com o comando registrado.
pub fn services() -> Vec<(String, String)> {
    let base = RegPath::new(Hive::Hklm, false, r"SYSTEM\CurrentControlSet\Services");
    base.subkeys()
        .into_iter()
        .map(|n| {
            let image = base.child(&n).string("ImagePath");
            (n, image)
        })
        .filter(|(_, image)| !image.is_empty())
        .collect()
}

/// Tarefas agendadas fora de \Microsoft, com o XML de cada uma (exige admin para ler todas).
pub fn tasks() -> Vec<(String, String)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, String)>) {
        for path in children(dir) {
            let name = format!(r"{prefix}\{}", file_name(&path));
            if path.is_dir() {
                if name != r"\Microsoft" {
                    walk(&path, &name, out);
                }
            } else if let Ok(bytes) = fs::read(&path) {
                let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                let text = if bytes.starts_with(&[0xff, 0xfe]) {
                    String::from_utf16_lossy(&units)
                } else {
                    String::from_utf8_lossy(&bytes).into_owned()
                };
                out.push((name, text));
            }
        }
    }
    let mut out = Vec::new();
    walk(&windir().join(r"System32\Tasks"), "", &mut out);
    out
}

/// Entradas de inicialização, serviços e tarefas que apontam para a pasta.
pub fn autostart(dir: &Path) -> Vec<Target> {
    let mut found = Vec::new();
    for (hive, wow32) in views() {
        for suffix in ["", "Once"] {
            let key = RegPath::new(hive, wow32, format!("{RUN}{suffix}"));
            let Ok(handle) = key.open(winreg::enums::KEY_READ) else { continue };
            for (name, _) in handle.enum_values().filter_map(Result::ok) {
                let target = Target::Value { key: key.clone(), name };
                let Target::Value { name, .. } = &target else { continue };
                if mentions(&key.string(name), dir) && !found.contains(&target) {
                    found.push(target);
                }
            }
        }
    }
    for base in shortcut_dirs() {
        for p in children(&base.join("Startup")) {
            if shortcut_mentions(&p, dir) {
                found.push(Target::Path(p));
            }
        }
    }
    found.extend(services().into_iter().filter(|(_, image)| mentions(image, dir)).map(|(n, _)| Target::Service(n)));
    found.extend(tasks().into_iter().filter(|(_, xml)| mentions(xml, dir)).map(|(n, _)| Target::Task(n)));
    found
}

/// Existe agora e a proteção permite removê-lo.
pub fn removable(target: &Target, others: &[App]) -> bool {
    match target {
        Target::Path(p) => p.exists() && protect::check_path(p, others).is_ok(),
        Target::Key(k) => k.exists() && protect::check_key(k, others).is_ok(),
        Target::Value { key, name } => {
            protect::check_value(key, name).is_ok()
                && key.open(winreg::enums::KEY_READ).is_ok_and(|k| k.get_raw_value(name).is_ok())
        }
        Target::Service(n) => protect::check_service(n).is_ok(),
        Target::PathEntry { key, name, entry } => {
            protect::check_path_entry(key, name, entry).is_ok() && key.string(name).contains(entry.as_str())
        }
        Target::Task(n) => {
            protect::check_task(n).is_ok() && windir().join(r"System32\Tasks").join(n.trim_start_matches('\\')).is_file()
        }
    }
}

/// Fora dos locais padrão de instalação, ou com subpasta típica de dados (ex.: bancos do
/// PostgreSQL), a pasta não vem pré-marcada.
fn may_hold_data(dir: &Path) -> bool {
    let standard = [("ProgramFiles", ""), ("ProgramFiles(x86)", ""), ("LOCALAPPDATA", "Programs")]
        .iter()
        .filter_map(|(var, sub)| env_path(var).map(|base| base.join(sub)))
        .any(|base| is_within(dir, &base));
    !standard || ["data", "saves", "userdata", "profiles", "projects"].iter().any(|d| dir.join(d).is_dir())
}

/// Projeto com histórico próprio: quem criou foi a pessoa, não o instalador.
pub fn is_project(target: &Target) -> bool {
    matches!(target, Target::Path(p) if p.join(".git").exists())
}

/// Pastas ao lado da instalação que citam o programa no nome (ex.: um kit de instalação seu).
fn neighbours(install: &Path, name: &str) -> Vec<PathBuf> {
    let Some(parent) = install.parent().filter(|_| name.len() >= 5) else { return Vec::new() };
    children(parent)
        .into_iter()
        .filter(|p| p.is_dir() && norm(p) != norm(install) && simplify(&file_name(p)).contains(name))
        .collect()
}

/// O texto é um caminho, sozinho, igual à pasta ou dentro dela.
pub fn is_path_in(text: &str, dir: &Path) -> bool {
    let path = Path::new(text.trim().trim_matches('"'));
    path.is_absolute() && is_within(path, dir)
}

/// Subchave que é do programa mesmo sem ter o nome dele: repete o nome da entrada de
/// desinstalação ou guarda a pasta de instalação.
/// `None` se não for. Só o nome igual, sob outro fabricante, é indício fraco e não vem marcado.
fn belongs(
    key: &RegPath,
    leaf: &str,
    same_vendor: bool,
    uninstall_name: &str,
    install: Option<&Path>,
) -> Option<Confidence> {
    if install.is_some_and(|dir| ["", "InstallLocation"].iter().any(|v| is_path_in(&key.string(v), dir))) {
        return Some(Confidence::High);
    }
    let named = !uninstall_name.is_empty() && leaf.eq_ignore_ascii_case(uninstall_name);
    named.then_some(if same_vendor { Confidence::High } else { Confidence::Medium })
}

struct Found<'a> {
    list: Vec<Residue>,
    others: &'a [App],
}

impl Found<'_> {
    /// Ignora o que a proteção recusaria e funde duplicatas, mantendo a maior confiança.
    fn add(&mut self, target: Target, evidence: &str, confidence: Confidence, user_data: bool) {
        if !removable(&target, self.others) {
            return;
        }
        let keep = is_project(&target);
        match self.list.iter_mut().find(|r| r.target == target) {
            Some(r) => r.confidence = if confidence > r.confidence { confidence } else { r.confidence },
            None => self.list.push(Residue { target, evidence: evidence.into(), confidence, user_data, keep }),
        }
    }

    fn folders(&mut self, base: &Path, name: &str, publisher: &str, user_data: bool) {
        for dir in children(base).into_iter().filter(|p| p.is_dir()) {
            let simple = simplify(&file_name(&dir));
            if simple == name {
                let c = if user_data { Confidence::Medium } else { Confidence::High };
                self.add(Target::Path(dir), "pasta com o nome do programa", c, user_data);
            } else if !publisher.is_empty() && simple == publisher {
                for sub in children(&dir) {
                    if simplify(&file_name(&sub)) == name {
                        self.add(Target::Path(sub), "pasta do fabricante/programa", Confidence::High, user_data);
                    }
                }
            } else if name.len() >= 5 && simple.contains(name) {
                self.add(Target::Path(dir), "nome de pasta parecido", Confidence::Low, user_data);
            }
        }
    }
}

/// `others` são os demais programas instalados (nunca inclui `app`).
pub fn scan(app: &App, others: &[App]) -> Vec<Residue> {
    scan_at(app, others, location(app, others))
}

/// Como `scan`, com a pasta de instalação lida antes de o desinstalador apagar essa informação.
pub fn scan_at(app: &App, others: &[App], known: Option<(PathBuf, Confidence)>) -> Vec<Residue> {
    let mut found = Found { list: Vec::new(), others };
    if app.source == Source::Store {
        // O próprio Windows remove o pacote; sobra, quando muito, a pasta de dados.
        if let (Some(local), false) = (env_path("LOCALAPPDATA"), app.family.is_empty()) {
            let data = local.join("Packages").join(&app.family);
            found.add(Target::Path(data), "dados do pacote", Confidence::High, true);
        }
        return found.list;
    }

    if let Some(key) = &app.key {
        found.add(Target::Key(key.clone()), "registro de desinstalação", Confidence::High, false);
    }

    if let Some((ref dir, confidence)) = known {
        let keeps_data = may_hold_data(dir);
        found.add(Target::Path(dir.clone()), "pasta de instalação", confidence, keeps_data);
        for key in crate::refs::classes(dir) {
            found.add(Target::Key(key), "registro que executa um arquivo do programa", Confidence::Medium, false);
        }
        for target in crate::refs::environment(dir) {
            found.add(target, "variável de ambiente que aponta para o programa", Confidence::Medium, false);
        }
        for target in autostart(dir) {
            found.add(target, "aponta para a pasta de instalação", confidence, false);
        }
        for base in shortcut_dirs() {
            for p in children(&base) {
                let inside = if p.is_dir() { children(&p) } else { vec![p] };
                for lnk in inside {
                    if shortcut_mentions(&lnk, dir) {
                        found.add(Target::Path(lnk), "atalho para o programa", confidence, false);
                    }
                }
            }
        }
        for (hive, wow32) in views() {
            let base = RegPath::new(hive, wow32, APP_PATHS);
            for sub in base.subkeys() {
                let key = base.child(&sub);
                if mentions(key.string("").trim_matches('"'), dir) {
                    found.add(Target::Key(key), "App Paths do programa", confidence, false);
                }
            }
        }
    }

    let (name, publisher) = (simplify(&app.name), vendor(&app.publisher));
    if name.len() < 3 {
        return found.list;
    }

    // Fora dos locais padrão (ex.: D:\App) as pastas vizinhas costumam ser da pessoa.
    if let Some((dir, _)) = &known {
        let standard = ["ProgramFiles", "ProgramFiles(x86)", "ProgramData", "LOCALAPPDATA", "APPDATA"]
            .iter()
            .filter_map(|var| env_path(var))
            .any(|base| is_within(dir, &base));
        if !standard {
            for p in neighbours(dir, &name) {
                let target = Target::Path(p);
                found.add(target.clone(), "pasta vizinha que cita o programa no nome", Confidence::Low, true);
                if let Some(r) = found.list.iter_mut().find(|r| r.target == target) {
                    r.keep = true;
                }
            }
        }
    }

    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramData"] {
        if let Some(base) = env_path(var) {
            found.folders(&base, &name, &publisher, false);
        }
    }
    if let Some(local) = env_path("LOCALAPPDATA") {
        found.folders(&local, &name, &publisher, true);
        found.folders(&local.join("Programs"), &name, &publisher, false);
        found.folders(&local.with_file_name("LocalLow"), &name, &publisher, true);
    }
    if let Some(roaming) = env_path("APPDATA") {
        found.folders(&roaming, &name, &publisher, true);
    }

    for base in shortcut_dirs() {
        for p in children(&base) {
            let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            if simplify(&stem) == name {
                found.add(Target::Path(p), "atalho ou grupo com o nome do programa", Confidence::Medium, false);
            }
        }
    }

    let install = known.as_ref().map(|(dir, _)| dir.as_path());
    let uninstall_name = app.key.as_ref().and_then(|k| k.path.rsplit('\\').next()).unwrap_or_default();
    for (hive, wow32) in views() {
        let software = RegPath::new(hive, wow32, "SOFTWARE");
        for sub in software.subkeys() {
            // `Classes` tem regras próprias em `refs`, sempre desmarcadas.
            if sub.eq_ignore_ascii_case("classes") {
                continue;
            }
            let simple = simplify(&sub);
            if simple == name {
                found.add(Target::Key(software.child(&sub)), "chave com o nome do programa", Confidence::Medium, hive == Hive::Hkcu);
            } else {
                let vendor_key = software.child(&sub);
                let same_vendor = !publisher.is_empty() && simple == publisher;
                let leaves = vendor_key.subkeys();
                let mut owned = 0;
                for leaf in &leaves {
                    let key = vendor_key.child(leaf);
                    let confidence = if same_vendor && simplify(leaf) == name {
                        Some(Confidence::High)
                    } else {
                        belongs(&key, leaf, same_vendor, uninstall_name, install)
                    };
                    if let Some(confidence) = confidence {
                        owned += 1;
                        found.add(Target::Key(key), "chave do fabricante/programa", confidence, hive == Hive::Hkcu);
                    }
                }
                // A chave do fabricante sai junto só se não sobrar nada nela nem programa dele instalado.
                let empty = vendor_key.open(winreg::enums::KEY_READ).is_ok_and(|k| k.enum_values().next().is_none());
                if same_vendor && owned == 1 && leaves.len() == 1 && empty && !others.iter().any(|a| vendor(&a.publisher) == publisher) {
                    found.add(Target::Key(vendor_key), "chave do fabricante, sem mais nada dentro", Confidence::Medium, hive == Hive::Hkcu);
                }
            }
        }
        // Entradas Uninstall órfãs com o mesmo nome.
        let uninstall = RegPath::new(hive, wow32, UNINSTALL);
        for sub in uninstall.subkeys() {
            let key = uninstall.child(&sub);
            let same_app = app.key.as_ref() == Some(&key);
            let owned = others.iter().any(|a| a.key.as_ref() == Some(&key));
            if !same_app && !owned && simplify(&key.string("DisplayName")) == name {
                found.add(Target::Key(key), "entrada de desinstalação com o mesmo nome", Confidence::Low, false);
            }
        }
    }

    found.list.sort_by(|a, b| b.confidence.partial_cmp(&a.confidence).unwrap_or(std::cmp::Ordering::Equal));
    // Um item dentro de uma pasta já listada seria removido junto com ela.
    let dirs: Vec<PathBuf> = found
        .list
        .iter()
        .filter_map(|r| match &r.target {
            Target::Path(p) if r.preselected() => Some(p.clone()),
            _ => None,
        })
        .collect();
    found.list.retain(|r| match &r.target {
        Target::Path(p) => !dirs.iter().any(|d| d != p && is_within(p, d)),
        _ => true,
    });
    found.list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifies_names() {
        assert_eq!(simplify("Meu App (x64) 2.4.1"), "meuapp");
        assert_eq!(simplify("7-Zip 23.01"), "7zip");
        assert_eq!(simplify("Office 365"), "office365");
        assert_eq!(simplify("Notepad++ (64-bit x64)"), "notepad");
        assert_eq!(vendor("Empresa Tal, Inc."), "empresatal");
    }

    #[test]
    fn finds_leftovers_of_fake_app() {
        use winreg::enums::*;
        let id = std::process::id();
        let dir = env_path("LOCALAPPDATA").unwrap().join("Programs").join(format!("LtFalso{id}"));
        fs::create_dir_all(&dir).unwrap();
        let key = RegPath::new(Hive::Hkcu, false, format!(r"{UNINSTALL}\LtFalso{id}"));
        let run = RegPath::new(Hive::Hkcu, false, RUN);
        key.root().create_subkey(&key.path).unwrap().0.set_value("DisplayName", &"x").unwrap();
        let value = format!("LtFalso{id}");
        run.open(KEY_SET_VALUE).unwrap().set_value(&value, &format!(r#""{}\a.exe""#, dir.display())).unwrap();

        let app = App {
            id: "falso".into(),
            name: format!("LtFalso{id}"),
            publisher: String::new(),
            version: String::new(),
            source: Source::Win32,
            location: Some(dir.clone()),
            uninstall_command: String::new(),
            key: Some(key.clone()),
            package: String::new(),
            family: String::new(),
            ..App::default()
        };
        let items = scan(&app, &[]);
        run.open(KEY_SET_VALUE).unwrap().delete_value(&value).unwrap();
        key.root().delete_subkey_all(&key.path).unwrap();
        fs::remove_dir_all(&dir).unwrap();

        let has = |t: Target| items.iter().any(|r| r.target == t && r.preselected());
        assert!(has(Target::Path(dir)), "{items:?}");
        assert!(has(Target::Key(key)), "{items:?}");
        assert!(has(Target::Value { key: run, name: value }), "{items:?}");
    }

    #[test]
    fn neighbour_folders_are_listed_and_kept() {
        let base = std::env::temp_dir().join(format!("limpatotal-vizinhas-{}", std::process::id()));
        let install = base.join("Exemplo");
        for dir in ["Exemplo", "KitExemploSetup", "Outro"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        assert_eq!(neighbours(&install, "exemplo"), [base.join("KitExemploSetup")]);
        assert!(neighbours(&install, "zip").is_empty());
        fs::remove_dir_all(&base).unwrap();

        let mut r = Residue {
            target: Target::Path(install),
            evidence: String::new(),
            confidence: Confidence::High,
            user_data: false,
            keep: false,
        };
        assert!(r.risk() == Risk::Low && r.preselected());
        r.keep = true;
        assert!(r.risk() == Risk::High && !r.preselected());
    }

    #[test]
    fn recognizes_paths_and_owned_keys() {
        let dir = Path::new(r"D:\Apps\Exemplo");
        assert!(is_path_in(r"D:\Apps\Exemplo", dir) && is_path_in("\"d:\\apps\\exemplo\\x.exe\"", dir));
        assert!(!is_path_in(r"D:\Apps\ExemploPro", dir) && !is_path_in("C:\\a;D:\\Apps\\Exemplo", dir));
        let key = RegPath::new(Hive::Hkcu, false, r"SOFTWARE\Inexistente");
        let named = |same_vendor| belongs(&key, "Exemplo (Desktop)", same_vendor, "exemplo (desktop)", None);
        assert_eq!((named(true), named(false)), (Some(Confidence::High), Some(Confidence::Medium)));
        assert_eq!(belongs(&key, "Outro", true, "", Some(dir)), None);
    }
}
