//! Profils de bac à sable logiques (§2.5, §13.2).
//!
//! Trois profils identiques sur tous les OS : `readonly`, `workspace-write`, `mcp-stdio`.
//! `full` n'est atteignable que par configuration explicite, serveur par serveur.
//!
//! Un profil **non applicable échoue fermé** : la commande est refusée, sauf dérogation
//! explicite par outil dans `policies.toml`, tracée dans l'audit.

use crate::{PlatformError, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProfileKind {
    ReadOnly,
    WorkspaceWrite,
    McpStdio,
    Full,
}

impl ProfileKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProfileKind::ReadOnly => "readonly",
            ProfileKind::WorkspaceWrite => "workspace-write",
            ProfileKind::McpStdio => "mcp-stdio",
            ProfileKind::Full => "full",
        }
    }
    pub fn parse(s: &str) -> Option<ProfileKind> {
        Some(match s {
            "readonly" => ProfileKind::ReadOnly,
            "workspace-write" => ProfileKind::WorkspaceWrite,
            "mcp-stdio" => ProfileKind::McpStdio,
            "full" => ProfileKind::Full,
            _ => return None,
        })
    }
}

/// Profil concret : le type logique, plus les chemins effectivement concernés.
#[derive(Debug, Clone)]
pub struct Profile {
    pub kind: ProfileKind,
    /// Répertoires en écriture (workspace, tmp, répertoire de données du serveur).
    pub writable: Vec<PathBuf>,
    /// Répertoires en lecture au-delà des chemins système.
    pub readable: Vec<PathBuf>,
    pub allow_network: bool,
    /// Chemins dont la **lecture** est refusée, même sous un profil qui lit le disque :
    /// clés SSH, base de Pénélope, secrets, configuration (issue #68).
    pub deny_read: Vec<PathBuf>,
    /// Motifs masqués dans les dossiers accordés, en expressions régulières absolues
    /// (`sandbox.hide`, #394) : refusés en lecture et en écriture comme `deny_read`.
    pub hide: Vec<String>,
    /// Dérogation explicite : le profil n'est pas appliqué, mais l'audit le sait.
    pub waived: bool,
    /// Trousseau ouvert malgré le profil : un serveur MCP dont le métier est de lire ses
    /// propres identifiants, déclaré dans `sandbox.allow_keychain_for` (issue #122). Le
    /// reste du profil ne change pas.
    pub allow_keychain: bool,
}

impl Profile {
    pub fn read_only() -> Self {
        Profile {
            kind: ProfileKind::ReadOnly,
            writable: Vec::new(),
            readable: Vec::new(),
            allow_network: false,
            deny_read: Vec::new(),
            hide: Vec::new(),
            waived: false,
            allow_keychain: false,
        }
    }

    pub fn workspace_write(workspace: impl Into<PathBuf>) -> Self {
        Profile {
            kind: ProfileKind::WorkspaceWrite,
            writable: vec![workspace.into(), std::env::temp_dir()],
            readable: Vec::new(),
            allow_network: false,
            deny_read: Vec::new(),
            hide: Vec::new(),
            waived: false,
            allow_keychain: false,
        }
    }

    pub fn mcp_stdio(data_dir: impl Into<PathBuf>, readable: Vec<PathBuf>) -> Self {
        Profile {
            kind: ProfileKind::McpStdio,
            writable: vec![data_dir.into(), std::env::temp_dir()],
            readable,
            allow_network: true,
            deny_read: Vec::new(),
            hide: Vec::new(),
            waived: false,
            allow_keychain: false,
        }
    }

    pub fn full() -> Self {
        Profile {
            kind: ProfileKind::Full,
            writable: Vec::new(),
            readable: Vec::new(),
            allow_network: true,
            deny_read: Vec::new(),
            hide: Vec::new(),
            waived: false,
            allow_keychain: false,
        }
    }

    pub fn with_network(mut self, yes: bool) -> Self {
        self.allow_network = yes;
        self
    }

    pub fn waive(mut self) -> Self {
        self.waived = true;
        self
    }

    pub fn with_keychain(mut self, yes: bool) -> Self {
        self.allow_keychain = yes;
        self
    }

    /// Vrai si le processus confiné ne joint pas le trousseau : il y verra « introuvable »
    /// ce qui y est pourtant rangé (issue #122).
    pub fn closes_keychain(&self) -> bool {
        self.kind != ProfileKind::Full && self.enforced() && !self.allow_keychain
    }

    /// Vrai si ce profil doit être imposé par le backend.
    pub fn enforced(&self) -> bool {
        !self.waived
            && (self.kind != ProfileKind::Full
                || (cfg!(target_os = "macos")
                    && (!self.allow_network || !self.deny_read.is_empty())))
    }
}

/// Commande réécrite pour s'exécuter sous le bac à sable.
#[derive(Debug, Clone)]
pub struct Wrapped {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// Couverture réellement obtenue sur cet OS (`penelope doctor` l'affiche, §2.5).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Coverage {
    pub backend: String,
    pub files: bool,
    pub network: bool,
    pub processes: bool,
    pub notes: String,
}

pub trait Sandbox: Send + Sync {
    fn coverage(&self) -> Coverage;
    /// Réécrit une commande pour l'exécuter sous le profil. Échoue si le profil ne peut
    /// pas être appliqué (échec fermé).
    fn wrap(
        &self,
        profile: &Profile,
        program: &std::path::Path,
        args: &[String],
    ) -> Result<Wrapped>;
}

/// Le chemin tel que donné, plus sa forme résolue quand elle diffère.
///
/// Seatbelt compare les chemins réels : `/var/folders/…` (dossier temporaire) ou `/tmp`
/// sont des liens vers `/private/…`, et une règle écrite sur le lien n'autorise rien.
/// Pour un chemin qui n'existe pas encore, on résout son plus proche ancêtre existant.
fn with_real_path(p: &std::path::Path) -> Vec<PathBuf> {
    let mut out = vec![p.to_path_buf()];
    let mut existing = p;
    let mut rest: Vec<&std::ffi::OsStr> = Vec::new();
    loop {
        if let Ok(real) = existing.canonicalize() {
            let mut full = real;
            for part in rest.iter().rev() {
                full.push(part);
            }
            if full != p {
                out.push(full);
            }
            return out;
        }
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent;
            }
            _ => return out,
        }
    }
}

/// Génère un profil Seatbelt (SBPL) pour macOS.
///
/// Le profil part d'un refus global, puis autorise le strict nécessaire. Les chemins sont
/// insérés sous forme de littéraux `subpath`, avec échappement des guillemets.
pub fn seatbelt_profile(p: &Profile) -> String {
    // Le profil full ouvre la session du propriétaire. Il ne vaut pas
    // approbation réseau et ne lève pas les exclusions explicites du lanceur.
    if p.kind == ProfileKind::Full {
        let mut rules = String::from("(version 1)\n(allow default)\n");
        if !p.allow_network {
            rules.push_str("(deny network*)\n");
        }
        for d in p.deny_read.iter().flat_map(|d| with_real_path(d)) {
            rules.push_str(&format!(
                "(deny file-read* file-write* (subpath \"{}\"))\n",
                esc(&d)
            ));
        }
        return rules;
    }
    let mut s = String::from("(version 1)\n(deny default)\n");
    s.push_str("(allow process-exec)\n(allow process-fork)\n(allow sysctl-read)\n");
    s.push_str("(allow mach-lookup)\n(allow signal (target self))\n");
    // Lecture : nécessaire pour charger les bibliothèques et lire le code.
    s.push_str("(allow file-read* (subpath \"/usr\") (subpath \"/bin\") (subpath \"/sbin\")\n");
    s.push_str("  (subpath \"/System\") (subpath \"/Library\") (subpath \"/opt\")\n");
    s.push_str("  (subpath \"/private/var/db\") (subpath \"/dev\") (literal \"/\"))\n");

    for r in p.readable.iter().flat_map(|r| with_real_path(r)) {
        s.push_str(&format!("(allow file-read* (subpath \"{}\"))\n", esc(&r)));
    }
    if p.kind == ProfileKind::ReadOnly {
        // Lecture du répertoire courant autorisée, aucune écriture.
        s.push_str("(allow file-read*)\n");
    } else {
        s.push_str("(allow file-read*)\n");
        for w in p.writable.iter().flat_map(|w| with_real_path(w)) {
            s.push_str(&format!(
                "(allow file-write* file-read* (subpath \"{}\"))\n",
                esc(&w)
            ));
        }
        // /dev/null et consorts, indispensables à tout processus.
        s.push_str(
            "(allow file-write-data (literal \"/dev/null\") (literal \"/dev/dtracehelper\"))\n",
        );
    }

    // En SBPL, la **dernière** règle qui correspond l'emporte : les refus de lecture
    // viennent donc après les autorisations, sinon `(allow file-read*)` les effacerait
    // (issue #68). Le trousseau est fermé aussi : `security find-generic-password -w`
    // depuis une commande ne doit pas rendre une clé.
    // Un chemin interdit en lecture l'est aussi en écriture (#383) : un workspace qui
    // englobe le dossier de données ne doit pas laisser une commande écrire un hook dans
    // `hooks.d/`, une clé dans `~/.ssh` ou une ligne dans la base.
    for d in p.deny_read.iter().flat_map(|d| with_real_path(d)) {
        s.push_str(&format!(
            "(deny file-read* file-write* (subpath \"{}\"))\n",
            esc(&d)
        ));
    }
    // Motifs masqués (#394) : `.env`, `.netrc`, clés, dans tout dossier accordé.
    for r in &p.hide {
        s.push_str(&format!(
            "(deny file-read* file-write* file-link (regex #\"{}\"))\n",
            r.replace('"', "\\\"")
        ));
    }
    // Le trousseau est fermé à tout profil imposé, même sans lecture refusée : une
    // configuration `deny_read = []` ne doit pas le rouvrir (issue #89). Seule une
    // déclaration explicite du propriétaire l'ouvre, et rien d'autre (issue #122).
    if p.kind != ProfileKind::Full && !p.allow_keychain {
        s.push_str("(deny mach-lookup (global-name \"com.apple.SecurityServer\"))\n");
    }

    if p.allow_network {
        s.push_str("(allow network*)\n");
        // Une socket Unix n'est pas du réseau à ouvrir : la socket RPC du daemon, celle de
        // Docker (l'hôte entier) ou d'un autre service local restent fermées (issue #91).
        // Seules la résolution DNS et l'agent SSH du propriétaire restent joignables.
        if p.kind != ProfileKind::Full {
            s.push_str("(deny network-outbound (remote unix-socket))\n");
            let mut allowed = vec![PathBuf::from("/private/var/run/mDNSResponder")];
            if let Some(agent) = std::env::var_os("SSH_AUTH_SOCK") {
                allowed.push(PathBuf::from(agent));
            }
            for a in allowed.iter().flat_map(|a| with_real_path(a)) {
                s.push_str(&format!(
                    "(allow network-outbound (remote unix-socket (path-literal \"{}\")))\n",
                    esc(&a)
                ));
            }
        }
    } else {
        s.push_str("(deny network*)\n");
    }
    s
}

fn esc(p: &std::path::Path) -> String {
    p.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

/// Vérifie qu'un chemin est bien sous l'un des répertoires autorisés en écriture.
/// Utilisé en défense en profondeur par les outils `fs_write` avant même le bac à sable.
pub fn is_within(path: &std::path::Path, roots: &[PathBuf]) -> bool {
    let canon = normalise(path);
    roots.iter().any(|r| canon.starts_with(normalise(r)))
}

/// Normalise un chemin sans toucher au disque : résout `.` et `..` textuellement.
///
/// Ne suit pas les liens symboliques (le bac à sable de l'OS s'en charge) ; sert à
/// rejeter tôt les `../../etc/passwd` évidents.
pub fn normalise(p: &std::path::Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn unsupported(profile: &Profile, os: &str) -> PlatformError {
    PlatformError::Unsupported(format!(
        "le profil de bac à sable `{}` n'est pas implémenté sur {os} : commande refusée \
         (échec fermé). Ajouter une dérogation explicite dans policies.toml pour passer outre.",
        profile.kind.as_str()
    ))
}

#[cfg(test)]
mod tests {

    /// #91 : le réseau ouvert n'ouvre pas les sockets Unix (daemon, Docker) ; la
    /// résolution DNS reste permise.
    #[test]
    fn open_network_still_closes_unix_sockets() {
        for p in [
            Profile::workspace_write("/tmp/ws").with_network(true),
            Profile::mcp_stdio("/tmp/data", Vec::new()),
        ] {
            let sbpl = seatbelt_profile(&p);
            let open = sbpl.find("(allow network*)").expect("réseau ouvert");
            let deny = sbpl
                .find("(deny network-outbound (remote unix-socket))")
                .unwrap_or_else(|| panic!("{sbpl}"));
            assert!(deny > open, "{sbpl}");
            assert!(
                sbpl.contains("(path-literal \"/private/var/run/mDNSResponder\")"),
                "{sbpl}"
            );
        }
        // Réseau fermé : tout est déjà refusé ; profil `full` : rien n'est imposé.
        assert!(!seatbelt_profile(&Profile::workspace_write("/tmp/ws")).contains("unix-socket"));
    }

    /// #89 : le trousseau est fermé à tout profil imposé, même sans lecture refusée.
    #[test]
    fn the_keychain_is_closed_to_every_enforced_profile() {
        for p in [
            Profile::read_only(),
            Profile::workspace_write("/tmp/ws"),
            Profile::mcp_stdio("/tmp/data", Vec::new()),
        ] {
            assert!(p.deny_read.is_empty());
            let sbpl = seatbelt_profile(&p);
            assert!(
                sbpl.contains("(deny mach-lookup (global-name \"com.apple.SecurityServer\"))"),
                "{:?} :\n{sbpl}",
                p.kind
            );
        }
    }

    /// #122 : le trousseau s'ouvre au seul profil qui le déclare, et le reste du profil
    /// ne bouge pas : mêmes lectures refusées, mêmes écritures, mêmes sockets.
    #[test]
    fn the_keychain_opens_only_for_a_profile_that_declares_it() {
        let deny = "(deny mach-lookup (global-name \"com.apple.SecurityServer\"))";
        let mut closed = Profile::mcp_stdio("/tmp/data", Vec::new());
        closed.deny_read = vec![PathBuf::from("/Users/essai/.ssh")];
        let open = closed.clone().with_keychain(true);
        let (closed_sbpl, open_sbpl) = (seatbelt_profile(&closed), seatbelt_profile(&open));
        assert!(closed_sbpl.contains(deny), "{closed_sbpl}");
        assert!(!open_sbpl.contains("SecurityServer"), "{open_sbpl}");
        assert_eq!(closed_sbpl.replace(&format!("{deny}\n"), ""), open_sbpl);
        assert!(closed.closes_keychain());
        assert!(!open.closes_keychain());
        assert!(open.enforced(), "le profil reste imposé");
        assert!(!Profile::full().closes_keychain());
    }

    /// #68 : le profil refuse la lecture des clés et des secrets **après** avoir autorisé
    /// la lecture du disque (en SBPL, la dernière règle l'emporte), et ferme le trousseau.
    #[test]
    fn denied_reads_come_after_the_allow_and_close_the_keychain() {
        let mut p = Profile::workspace_write("/tmp/ws");
        p.deny_read = vec![
            PathBuf::from("/Users/essai/.ssh"),
            PathBuf::from("/Users/essai/Library/Application Support/Penelope/secrets.enc"),
        ];
        let sbpl = seatbelt_profile(&p);
        let allow_at = sbpl
            .find("(allow file-read*)\n")
            .expect("autorisation générale");
        let deny_at = sbpl
            .find("(deny file-read* file-write* (subpath \"/Users/essai/.ssh\"))")
            .expect("refus des clés SSH");
        assert!(
            deny_at > allow_at,
            "le refus doit venir après l'autorisation :\n{sbpl}"
        );
        assert!(sbpl.contains("secrets.enc"), "{sbpl}");
        // #394 : les motifs masqués deviennent des refus `regex`, après les autorisations.
        let mut h = p.clone();
        h.hide = vec!["^/ws/(.*/)?\\.env$".into()];
        let hidden = seatbelt_profile(&h);
        let at = hidden
            .find("(deny file-read* file-write* file-link (regex #\"^/ws/(.*/)?\\.env$\"))")
            .expect("motif masqué");
        assert!(at > allow_at, "{hidden}");
        assert!(
            sbpl.contains("(deny mach-lookup (global-name \"com.apple.SecurityServer\"))"),
            "le trousseau doit être fermé :\n{sbpl}"
        );

        // Profil `full` : aucune restriction, c'est son rôle.
        let mut f = Profile::full();
        f.deny_read = vec![PathBuf::from("/Users/essai/.ssh")];
        assert!(!seatbelt_profile(&f).contains("SecurityServer"));
    }
    #[cfg(unix)]
    #[test]
    fn symlinked_workspaces_are_allowed_by_their_real_path() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("reel");
        std::fs::create_dir_all(&real).unwrap();
        let link = dir.path().join("lien");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let profile = seatbelt_profile(&Profile::workspace_write(link.join("run-1")));
        let resolved = real.canonicalize().unwrap().join("run-1");
        assert!(
            profile.contains(&format!("(subpath \"{}\")", resolved.display())),
            "le chemin réel d'un dossier encore inexistant est autorisé :\n{profile}"
        );
        assert!(profile.contains(&format!("(subpath \"{}\")", link.join("run-1").display())));
    }

    use super::*;
    use std::path::Path;

    #[test]
    fn profile_kinds_roundtrip() {
        for k in [
            ProfileKind::ReadOnly,
            ProfileKind::WorkspaceWrite,
            ProfileKind::McpStdio,
            ProfileKind::Full,
        ] {
            assert_eq!(ProfileKind::parse(k.as_str()), Some(k));
        }
    }

    #[test]
    fn full_profile_is_not_enforced() {
        assert!(!Profile::full().enforced());
        assert!(Profile::workspace_write("/w").enforced());
        assert!(!Profile::workspace_write("/w").waive().enforced());
    }

    #[test]
    fn seatbelt_denies_by_default_and_allows_workspace() {
        let p = Profile::workspace_write("/tmp/ws");
        let s = seatbelt_profile(&p);
        assert!(s.starts_with("(version 1)\n(deny default)"));
        assert!(s.contains("(allow file-write* file-read* (subpath \"/tmp/ws\"))"));
        assert!(s.contains("(deny network*)"));
    }

    #[test]
    fn seatbelt_readonly_has_no_write_rule() {
        let s = seatbelt_profile(&Profile::read_only());
        assert!(!s.contains("file-write*"), "{s}");
    }

    #[test]
    fn seatbelt_escapes_quotes_in_paths() {
        let p = Profile::workspace_write(PathBuf::from("/tmp/a\"b"));
        assert!(seatbelt_profile(&p).contains("/tmp/a\\\"b"));
    }

    #[test]
    fn network_toggle() {
        assert!(seatbelt_profile(&Profile::mcp_stdio("/d", vec![])).contains("(allow network*)"));
        assert!(
            seatbelt_profile(&Profile::workspace_write("/w").with_network(true))
                .contains("(allow network*)")
        );
    }

    #[test]
    fn path_containment_rejects_traversal() {
        let roots = vec![PathBuf::from("/tmp/ws")];
        assert!(is_within(Path::new("/tmp/ws/a/b.txt"), &roots));
        assert!(!is_within(Path::new("/tmp/autre/b.txt"), &roots));
        assert!(
            !is_within(Path::new("/tmp/ws/../etc/passwd"), &roots),
            "la traversée doit être rejetée avant même le bac à sable"
        );
    }

    #[test]
    fn normalise_resolves_dots() {
        assert_eq!(
            normalise(Path::new("/a/b/../c/./d")),
            PathBuf::from("/a/c/d")
        );
    }
}
