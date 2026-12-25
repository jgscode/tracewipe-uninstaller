//! Preferências, gravadas na pasta de dados (só de administradores quando elevado): quem puder
//! mudar o local da quarentena decide o que o app restaura com privilégios.
use crate::protect::{self, is_within, norm};
use crate::remove::Backup;
use crate::sys::{self, env_path, windir};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const FILE: &str = "config.json";
/// Subpasta criada dentro do local escolhido; só ela recebe permissões restritas.
const FOLDER: &str = "TraceWipe";
/// Marca de que a subpasta é nossa, e pode ser usada de novo.
const MARK: &str = "tracewipe.quarentena";

#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Debug)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    /// `None` usa a própria pasta de dados.
    quarantine_dir: Option<PathBuf>,
    /// Locais usados antes: os backups continuam lá e continuam listados.
    previous_dirs: Vec<PathBuf>,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    pub minimize_to_tray: bool,
    pub default_backup: Backup,
    pub theme: Theme,
    /// Colunas da lista, na ordem escolhida. Texto, para uma chave desconhecida não invalidar o arquivo.
    pub columns: Vec<String>,
}

impl Settings {
    /// Arquivo ausente usa os padrões; ilegível também, mas com aviso.
    pub fn load(data: &Path) -> (Self, Option<String>) {
        let (settings, warning) = match fs::read(data.join(FILE)) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(settings) => (settings, None),
                Err(e) => (Self::default(), Some(format!("Configurações ilegíveis, usando os padrões: {e}"))),
            },
            Err(_) => (Self::default(), None),
        };
        settings.protect_folders();
        (settings, warning)
    }

    pub fn save(&self, data: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        fs::write(data.join(FILE), json).map_err(|e| format!("configurações não gravadas: {e}"))?;
        self.protect_folders();
        Ok(())
    }

    fn protect_folders(&self) {
        protect::keep(self.quarantine_dir.iter().chain(&self.previous_dirs).cloned().collect());
    }

    /// Onde guardar os próximos backups. Se o local escolhido sumiu (disco removido), é erro:
    /// nunca trocar de lugar em silêncio.
    pub fn quarantine_root(&self, data: &Path) -> Result<PathBuf, String> {
        self.quarantine_root_as(data, sys::is_admin())
    }

    fn quarantine_root_as(&self, data: &Path, admin: bool) -> Result<PathBuf, String> {
        match &self.quarantine_dir {
            None => Ok(data.to_path_buf()),
            Some(dir) if usable(dir, admin) => Ok(dir.clone()),
            Some(dir) => Err(format!(
                "a pasta de quarentena {} não está acessível; reconecte o disco ou mude em Configurações",
                dir.display()
            )),
        }
    }

    /// Todos os lugares que podem ter backups.
    pub fn quarantine_roots(&self, data: &Path) -> Vec<PathBuf> {
        self.quarantine_roots_as(data, sys::is_admin())
    }

    fn quarantine_roots_as(&self, data: &Path, admin: bool) -> Vec<PathBuf> {
        let mut roots = vec![data.to_path_buf()];
        for dir in self.quarantine_dir.iter().chain(&self.previous_dirs) {
            if usable(dir, admin) && !roots.iter().any(|r| norm(r) == norm(dir)) {
                roots.push(dir.clone());
            }
        }
        roots
    }

    /// `chosen` é a pasta escolhida pela pessoa; `None` volta ao padrão. Nada é movido.
    pub fn set_quarantine(&mut self, chosen: Option<&Path>) -> Result<(), String> {
        self.set_quarantine_as(chosen, sys::is_admin())
    }

    fn set_quarantine_as(&mut self, chosen: Option<&Path>, admin: bool) -> Result<(), String> {
        let known: Vec<PathBuf> = self.quarantine_dir.iter().chain(&self.previous_dirs).cloned().collect();
        let new = chosen.map(|dir| prepare(dir, admin, &known)).transpose()?;
        if let Some(old) = std::mem::replace(&mut self.quarantine_dir, new)
            && !self.previous_dirs.contains(&old)
        {
            self.previous_dirs.push(old);
        }
        Ok(())
    }
}

/// Recusa lugares onde as permissões não seguram o conteúdo ou onde um programa comum mandaria.
fn check_location(chosen: &Path, admin: bool) -> Result<(), String> {
    let deny = |why: &str| Err(format!("{}: {why}", chosen.display()));
    let text = norm(chosen);
    if !chosen.is_absolute() || text.as_bytes().get(1) != Some(&b':') || text.contains("..") {
        return deny("escolha uma pasta num disco local");
    }
    if is_within(chosen, &windir()) {
        return deny("não use a pasta do Windows");
    }
    let users = env_path("USERPROFILE").and_then(|p| p.parent().map(Path::to_path_buf));
    if admin && users.is_some_and(|u| is_within(chosen, &u)) {
        return deny("pastas de usuário não protegem os backups; escolha outra, como D:\\Backups");
    }
    if chosen.ancestors().any(protect::is_reparse) {
        return deny("o caminho passa por um link ou junction");
    }
    if !sys::is_fixed_ntfs(chosen) {
        return deny("precisa ser um disco fixo com NTFS");
    }
    Ok(())
}

/// A marca sozinha não prova nada: quem escreve no disco pode trocar a pasta por outra, com um
/// manifesto falso. Elevado, só vale pasta que pertença aos administradores.
fn usable(dir: &Path, admin: bool) -> bool {
    dir.join(MARK).is_file() && !dir.ancestors().any(protect::is_reparse) && (!admin || sys::owned_by_admins(dir))
}

/// `known` são as quarentenas já criadas por nós; qualquer outra subpasta existente é recusada.
fn prepare(chosen: &Path, admin: bool, known: &[PathBuf]) -> Result<PathBuf, String> {
    check_location(chosen, admin)?;
    let dir = chosen.join(FOLDER);
    if known.iter().any(|k| norm(k) == norm(&dir)) && usable(&dir, admin) {
        return Ok(dir);
    }
    // `create_dir` falha se já existir, mesmo vazia: poderia ter permissões de outra pessoa.
    fs::create_dir(&dir).map_err(|e| format!("não foi possível criar {}: {e}", dir.display()))?;
    let done = if admin { sys::restrict(&dir).and_then(|()| sys::give_to_admins(&dir)) } else { Ok(()) }
        .and_then(|()| fs::write(dir.join(MARK), "").map_err(|e| e.to_string()));
    if let Err(e) = done {
        let _ = fs::remove_dir(&dir);
        return Err(e);
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remove::{self, Target};

    #[test]
    fn keeps_old_places_and_refuses_folders_in_use() {
        let base = std::env::temp_dir().join(format!("tracewipe-config-{}", std::process::id()));
        let (data, one, two) = (base.join("dados"), base.join("um"), base.join("dois"));
        for dir in [&data, &one, &two] {
            fs::create_dir_all(dir).unwrap();
        }
        assert_eq!(Settings::load(&data), (Settings::default(), None));
        fs::write(data.join(FILE), "não é json").unwrap();
        assert!(Settings::load(&data).1.is_some());

        let mut settings = Settings { close_to_tray: true, ..Settings::default() };
        settings.set_quarantine_as(Some(&one), false).unwrap();
        settings.save(&data).unwrap();
        assert_eq!(Settings::load(&data).0, settings);
        assert_eq!(settings.quarantine_root_as(&data, false), Ok(one.join(FOLDER)));
        assert!(protect::check_path(&one.join(FOLDER).join("x"), &[]).is_err());

        // Subpasta que não criamos, mesmo vazia ou com a marca: recusada, e a escolha anterior continua.
        fs::create_dir(two.join(FOLDER)).unwrap();
        assert!(settings.set_quarantine_as(Some(&two), false).is_err());
        fs::write(two.join(FOLDER).join(MARK), "").unwrap();
        fs::write(two.join(FOLDER).join("alheio.txt"), "x").unwrap();
        assert!(settings.set_quarantine_as(Some(&two), false).is_err());
        assert!(settings.set_quarantine_as(Some(Path::new(r"\\servidor\pasta")), false).is_err());
        assert_eq!(settings.quarantine_root_as(&data, false), Ok(one.join(FOLDER)));

        assert!(check_location(&two, true).is_err(), "perfil de usuário com elevação");
        settings.set_quarantine(None).unwrap();
        assert_eq!(settings.quarantine_root_as(&data, false), Ok(data.clone()));
        assert_eq!(settings.quarantine_roots_as(&data, false), [data.clone(), one.join(FOLDER)]);

        // Backups em dois lugares: os dois listados, e cada um restaura de onde está.
        let file = |name: &str| {
            let path = base.join("programa").join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, name).unwrap();
            path
        };
        let take = |path: &Path, root: &Path| {
            let item = Target::Path(path.to_path_buf());
            let log = remove::remove(&[item], &[], Backup::Quarantine, root, "teste").unwrap();
            assert!(log[0].starts_with("OK") && !path.exists(), "{log:?}");
        };
        let (old, new) = (file("antigo.txt"), file("novo.txt"));
        take(&old, &one.join(FOLDER));
        take(&new, &settings.quarantine_root_as(&data, false).unwrap());
        let backups = remove::list_all(&settings.quarantine_roots_as(&data, false));
        assert_eq!(backups.len(), 2, "{backups:?}");
        for (root, id, ..) in &backups {
            remove::restore(root, id).unwrap();
        }
        assert!(old.is_file() && new.is_file());

        // Disco que sumiu: erro, sem voltar ao padrão sozinho.
        settings.set_quarantine_as(Some(&one), false).unwrap();
        fs::remove_dir_all(&one).unwrap();
        assert!(settings.quarantine_root_as(&data, false).is_err());
        protect::keep(Vec::new());
        fs::remove_dir_all(base).unwrap();
    }
}
