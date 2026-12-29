//! Contrôles des secrets : caviardage, formulaires, intégrité, trousseau, journaux.

use super::*;
use penelope_kernel::time::InstantExt as _;

/// #153 : le rédacteur rend, sur un corpus fixe, dans un délai.
///
/// Une récursion infinie sur une référence `${SECRET:` orpheline a fait déborder la pile
/// du thread écrivain au démarrage, et revenir en arrière deux versions de suite. Le
/// processus était abattu (`abort`) avant d'écrire une ligne de journal : rien ne pouvait
/// le dire. Ce contrôle passe le corpus dans un thread à **petite** pile, à part : une
/// boucle y meurt sans emporter le daemon, et l'absence de réponse est l'alerte.
pub async fn redactor_check() -> DoctorCheck {
    const ID: &str = "redactor";
    const LABEL: &str = "Rédacteur de secrets";
    const CORPUS: &[&str] = &[
        "${SECRET:telegram_bot_token}",
        "secrets via ${SECRET:…}",
        "${SECRET:timeperformance</pre>",
        "${SECRET:",
        "${SECRET:a} puis ${SECRET:",
        "sk-proj-0123456789abcdef0123456789abcdef0123456789abcdef",
        "deadbeef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "{\"token\": \"ghp_0123456789abcdef0123456789abcdef0123\"}",
        "ligne ordinaire, sans rien à masquer",
    ];
    // Le travail part dans un processus léger à lui : un débordement de pile abat le
    // processus entier, on ne peut donc pas l'exécuter ici et espérer le rattraper. Le
    // délai attrape aussi bien une boucle infinie qu'une lenteur pathologique.
    let work = tokio::task::spawn_blocking(|| {
        for c in CORPUS {
            let _ = penelope_observe::redact(c);
        }
    });
    match tokio::time::timeout(std::time::Duration::from_secs(5), work).await {
        Ok(Ok(())) => DoctorCheck::ok(
            ID,
            LABEL,
            format!("{} formes rendues, références orphelines comprises", CORPUS.len()),
        ),
        Ok(Err(e)) => DoctorCheck::fail(
            ID,
            LABEL,
            format!("le rédacteur a échoué : {e}"),
            Some("`penelope doctor --json` et ouvrir une issue : rien ne doit faire échouer le rédacteur".into()),
        ),
        Err(_) => DoctorCheck::fail(
            ID,
            LABEL,
            "le rédacteur n'a pas rendu en 5 s sur un corpus de neuf textes".to_string(),
            Some(
                "boucle probable : le daemon mourra au prochain texte de cette forme. \
                 Ne pas mettre à jour avant correction"
                    .into(),
            ),
        ),
    }
}

/// #150 : la part des appels `shell_exec` qui collent plusieurs commandes. Sept jours
/// d'appels, pour voir la consigne « une commande par appel » agir — le 20/09, 383 des
/// 549 appels portaient un `&&`, et 129 des 166 cartes portaient sur une ligne collée.
///
/// Une `liste` (`a && b`) est autorisable une fois pour toutes ; une `composee` (`;`,
/// `$(…)`, redirection) ne l'est pas, et redemande à chaque appel : c'est elle qu'on
/// compte.
pub async fn glued_lines_check(s: &Services) -> DoctorCheck {
    const ID: &str = "shell_lines";
    const LABEL: &str = "Lignes de commande collées";
    let since = (s.clock.now_utc() - penelope_kernel::time::days(7)).iso_millis();
    let rows: Vec<(String, i64)> = s
        .store
        .read(move |c| {
            let mut st = c.prepare(
                "SELECT COALESCE(json_extract(payload, '$.shape'), 'inconnue'), COUNT(*)
                 FROM events
                 WHERE kind = 'tool.result' AND ts >= ?1
                   AND json_extract(payload, '$.tool') = 'shell_exec'
                 GROUP BY 1",
            )?;
            let r = st.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(r.collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap_or_default();
    let count = |k: &str| {
        rows.iter()
            .find(|(s, _)| s == k)
            .map(|(_, n)| *n)
            .unwrap_or(0)
    };
    let (simple, list, composed) = (count("simple"), count("liste"), count("composee"));
    let total = simple + list + composed;
    if total == 0 {
        return DoctorCheck::ok(ID, LABEL, "aucun appel `shell_exec` en sept jours");
    }
    let share = |n: i64| (n as f64 * 100.0 / total as f64).round() as i64;
    let detail = format!(
        "{total} appels en 7 jours : {}% une commande, {}% listes `&&`, {}% composées",
        share(simple),
        share(list),
        share(composed)
    );
    // Une ligne composée sur cinq : la consigne n'agit pas, et chaque appel redemande.
    if share(composed) > 20 {
        return DoctorCheck::fail(
            ID,
            LABEL,
            detail,
            Some(
                "une commande composée ne peut porter aucune règle : elle redemande à \
                 chaque fois. Demander une commande par appel"
                    .into(),
            ),
        );
    }
    DoctorCheck::ok(ID, LABEL, detail)
}

/// #149 : un formulaire en cours retient le texte tapé dans son sujet. Oublié ouvert, il
/// avale les messages du propriétaire sans que rien ne le dise. Au-delà d'une heure, il
/// est signalé avec son sujet.
pub async fn open_forms_check(s: &Services) -> DoctorCheck {
    const ID: &str = "telegram_forms";
    const LABEL: &str = "Formulaires Telegram en cours";
    const STALE_MS: i64 = 3_600_000;
    let rows: Vec<(String, String)> = s
        .store
        .read(|c| {
            let mut st = c.prepare("SELECT k, v FROM kv WHERE k LIKE 'tg.form.%' AND v != ''")?;
            let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(r.collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap_or_default();
    let now = s.clock.now_ms();
    let mut stale: Vec<String> = Vec::new();
    for (key, raw) in &rows {
        let pending: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
        let since = pending["since"]
            .as_str()
            .and_then(|t| penelope_kernel::time::parse(t).ok())
            .map(|t| t.as_millisecond());
        // Sans horodatage (formulaire ouvert avant #149), on ne présume rien.
        if since.is_some_and(|t| now - t > STALE_MS) {
            let place = key.rsplit_once('.').map(|(_, t)| t).unwrap_or_default();
            stale.push(format!(
                "{} (sujet {place}, depuis {})",
                pending["choice"].as_str().unwrap_or("formulaire"),
                pending["since"].as_str().unwrap_or("?")
            ));
        }
    }
    if stale.is_empty() {
        return DoctorCheck::ok(ID, LABEL, format!("{} en cours, aucun oublié", rows.len()));
    }
    DoctorCheck::fail(
        ID,
        LABEL,
        format!(
            "{} ouvert(s) depuis plus d'une heure : {}. Ils retiennent le texte tapé dans \
             leur sujet",
            stale.len(),
            stale.join(" ; ")
        ),
        Some("les abandonner depuis leur carte (« ✖️ Abandonner »)".into()),
    )
}

/// Un `penelope.db` hors de l'emplacement de la base (#469) : ce n'est pas la base, et qui
/// l'ouvre par erreur lit une base vide. Rien dans Pénélope ne l'écrit ; il est nommé, avec
/// la commande qui l'efface s'il est vide. Rien n'est effacé d'office.
pub fn stray_database_checks(s: &Services) -> Vec<DoctorCheck> {
    let dirs = &s.platform.dirs;
    dirs.stray_databases()
        .into_iter()
        .map(|path| {
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let (what, fix) = if bytes == 0 {
                ("vide".to_string(), Some(format!("rm '{}'", path.display())))
            } else {
                (
                    format!("{bytes} octet(s), à examiner avant de l'effacer"),
                    None,
                )
            };
            DoctorCheck::fail(
                "db.stray",
                "Base hors emplacement",
                format!(
                    "{} ({what}) n'est pas la base, qui est {} : aucun code de Pénélope n'écrit \
                     là, et qui lit ce fichier lit autre chose que la base",
                    path.display(),
                    dirs.db_path().display()
                ),
                fix,
            )
        })
        .collect()
}

/// L'intégrité de la base : celle du **fichier**, lue par une connexion neuve.
///
/// Le 21/09, trois `doctor` d'affilée ont rendu « malformed inverted index for FTS5 », sur
/// une table différente à chaque fois, avec pour seule correction proposée
/// `penelope restore --latest` : onze heures de conversations perdues si le propriétaire
/// la suivait, et l'option n'existe même pas (`penelope restore <fichier>`). Le fichier
/// était intègre (#158). La cause est venue plus tard (#468) : le contrôle tournait sur un
/// lecteur du pool, et une connexion qui a déjà cherché dans un index FTS5 l'accuse à tort
/// dès qu'une autre y écrit. `Store::integrity` ouvre donc la sienne.
///
/// Restent trois verdicts : sain, index dérivé à reconstruire, données atteintes. Jamais
/// de restauration proposée pour un index.
pub fn integrity_check_of(s: &Services) -> DoctorCheck {
    const ID: &str = "db";
    const LABEL: &str = "Base SQLite";
    let report = match s.store.integrity_report() {
        Ok(r) => r,
        Err(e) => return DoctorCheck::fail(ID, LABEL, e.to_string(), None).critical(),
    };

    if report.sound() {
        return DoctorCheck::ok(ID, LABEL, "intègre");
    }

    // Des index dérivés seulement : rien de perdu.
    if let Some(tables) = report.fts_only() {
        return DoctorCheck::fail(
            ID,
            LABEL,
            format!(
                "index de recherche à reconstruire ({}) — aucune donnée première n'y vit, \
                 la recherche se rebâtit des messages et du vault",
                tables.join(", ")
            ),
            Some("penelope store rebuild".into()),
        );
    }

    // Là seulement, la base est vraiment atteinte. La consigne dit ce qu'on perd, et
    // nomme une commande qui existe : `restore --latest` n'a jamais existé.
    let archive = latest_archive(&s.platform.dirs.data().join("backups"));
    let lost = match &archive {
        Some(a) => format!(" ; dernière sauvegarde : {a}, tout ce qui suit serait perdu"),
        None => " ; aucune sauvegarde n'a été trouvée".to_string(),
    };
    DoctorCheck::fail(
        ID,
        LABEL,
        format!("{}{lost}", report.verdict()),
        Some(match &archive {
            Some(a) => format!("penelope stop, puis penelope restore {a}"),
            None => "penelope stop, puis penelope restore <fichier de sauvegarde>".into(),
        }),
    )
    .critical()
}

/// La sauvegarde la plus récente du dépôt local, par son nom (horodaté).
fn latest_archive(dir: &std::path::Path) -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.ends_with(".tar.gz.enc").then_some(n)
        })
        .collect();
    names.sort();
    names.pop()
}

/// #148 : le magasin de secrets acceptait les clés d'API et refusait un `Grant` de 4 Ko,
/// en recopiant ses jetons dans le message d'erreur. Le contrôle écrit, relit et efface
/// un secret de 8 Ko : la panne se voit avant qu'un secret la rencontre.
pub fn secret_roundtrip_check(s: &Services) -> DoctorCheck {
    secret_roundtrip_of(s.platform.secrets.as_ref())
}

/// Le contrôle, sur un magasin quelconque : c'est ce qui le rend vérifiable sans toucher
/// au Trousseau de la machine.
pub fn secret_roundtrip_of(store: &dyn penelope_platform::secrets::SecretStore) -> DoctorCheck {
    const ID: &str = "secret_roundtrip";
    const LABEL: &str = "Magasin de secrets : aller-retour de 8 Ko";
    const NAME: &str = "penelope.doctor.roundtrip";
    let value = "x".repeat(8 * 1024);
    const UNLOCK: &str = "déverrouiller le Trousseau (`security unlock-keychain`), ou forcer \
                          le repli fichier chiffré avec `PENELOPE_SECRETS=file`";
    // L'essai ne laisse rien derrière lui, quelle que soit l'étape qui échoue.
    let fail = |detail: String, fix: &str| {
        let _ = store.delete(NAME);
        DoctorCheck::fail(ID, LABEL, detail, Some(fix.to_string()))
    };
    if let Err(e) = store.set(NAME, &value) {
        return fail(
            format!(
                "écriture refusée : {}",
                penelope_observe::redact(&e.to_string())
            ),
            UNLOCK,
        );
    }
    match store.get(NAME) {
        Ok(Some(back)) if back == value => {}
        // Le magasin a répondu, et il a répondu autre chose : ce n'est pas un Trousseau
        // verrouillé — proposer de le déverrouiller envoie chercher là où il n'y a rien
        // (issue #157). La forme de ce qui revient nomme le vrai coupable.
        Ok(Some(back)) => {
            let hexa = back.len() >= 2
                && back.len().is_multiple_of(2)
                && back.bytes().all(|b| b.is_ascii_hexdigit());
            return fail(
                format!(
                    "relecture altérée : {} octets écrits, {} relus{}. Le magasin répond, \
                     il rend une autre valeur : le Trousseau n'est pas en cause.",
                    value.len(),
                    back.len(),
                    if hexa { ", en hexadécimal" } else { "" }
                ),
                "signaler l'anomalie : un secret long est écrit puis relu faux (issue \
                 #157) ; en attendant, `PENELOPE_SECRETS=file` écrit hors du Trousseau",
            );
        }
        Ok(None) => return fail("écrit puis introuvable".into(), UNLOCK),
        // `security` n'a pas répondu : verrouillé, absent, ou refusé.
        Err(e) => {
            return fail(
                format!(
                    "relecture refusée : {}",
                    penelope_observe::redact(&e.to_string())
                ),
                UNLOCK,
            );
        }
    }
    if let Err(e) = store.delete(NAME) {
        return fail(
            format!(
                "suppression refusée : {}",
                penelope_observe::redact(&e.to_string())
            ),
            UNLOCK,
        );
    }
    DoctorCheck::ok(
        ID,
        LABEL,
        format!("{} : 8 Ko écrits, relus, effacés", store.backend()),
    )
}

/// Secret en clair dans une demande d'approbation ou la file Telegram des 30 derniers
/// jours (issue #134) : ce qui a été écrit avant la rédaction de ces deux chemins.
pub async fn stored_secret_check(s: &Services) -> DoctorCheck {
    const ID: &str = "stored_secrets";
    const LABEL: &str = "Aucun secret dans les demandes ni la file Telegram";
    let since = penelope_kernel::time::millis(s.clock.now_ms() - 30 * 86_400_000)
        .unwrap_or_default()
        .iso_millis();
    // Un curseur SQLite par table, jusqu'à épuisement, sans charger les payloads en bloc.
    let mut count = 0;
    let mut shown = Vec::new();
    let mut errors = 0;
    let mut progress = false;
    for table in ["approval_requests", "tg_outbox"] {
        let since = since.clone();
        let scan = s
            .store
            .read(move |c| {
                let mut st = c.prepare(&format!(
                    "SELECT id,payload FROM {table} WHERE created_at>=?1 ORDER BY id"
                ))?;
                let mut rows = st.query([since])?;
                let mut seen = false;
                let mut found = 0;
                let mut examples = Vec::new();
                let complete = loop {
                    match rows.next() {
                        Ok(Some(r)) => {
                            let (Ok(id), Ok(body)) = (r.get::<_, String>(0), r.get::<_, String>(1))
                            else {
                                break false;
                            };
                            seen = true;
                            if let Some(k) = penelope_observe::redact::stored_secret_kind(&body) {
                                found += 1;
                                if examples.len() < 5 {
                                    examples.push(format!(
                                        "{table} {} ({k})",
                                        penelope_observe::redact(&id)
                                    ));
                                }
                            }
                        }
                        Ok(None) => break true,
                        Err(_) => break false,
                    }
                };
                Ok((seen || complete, complete, found, examples))
            })
            .await;
        match scan {
            Ok((read, complete, n, examples)) => {
                progress |= read;
                errors += usize::from(!complete);
                count += n;
                shown.extend(examples.into_iter().take(5 - shown.len()));
            }
            Err(_) => errors += 1,
        }
    }
    if count == 0 && errors == 0 {
        return DoctorCheck::ok(ID, LABEL, "30 derniers jours vérifiés");
    }
    let mut detail = Vec::new();
    if count > 0 {
        let more = if count > 5 { " ; …" } else { "" };
        detail.push(format!(
            "{count} ligne(s) en clair : {}{more}",
            shown.join(" ; ")
        ));
        detail.push(match s.kv_get(crate::purge::REDACTION_DONE).await {
            Ok(Some(_)) => "rattrapage local déjà effectué".into(),
            Ok(None) => "rattrapage local non terminé".into(),
            Err(_) => "état du rattrapage inconnu".into(),
        });
    }
    if errors > 0 {
        detail.push(incomplete(progress, errors));
    }
    DoctorCheck::fail(ID,LABEL,detail.join(". "),Some(if count>0 {
        "révoquer les secrets exposés et vérifier les messages livrés et sauvegardes séparément"
    } else {"vérifier la base et relancer le contrôle"}.into()))
}

fn incomplete(progress: bool, errors: usize) -> String {
    let state = if progress {
        "contrôle partiel"
    } else {
        "échec de lecture"
    };
    format!("{state}, {errors} source(s) non vérifiée(s) intégralement")
}

fn scan_log(path: &std::path::Path, kinds: &mut Vec<&'static str>) -> std::io::Result<bool> {
    use std::io::{BufRead, Read};
    const LIMIT: u64 = 64 * 1024 * 1024;
    let file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut reader = std::io::BufReader::new(file.take(LIMIT));
    let mut bytes = 0;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if let Some(k) = penelope_observe::leaked_secret_kind(&line)
            && !kinds.contains(&k)
        {
            kinds.push(k);
        }
    }
    Ok(bytes == size && reader.get_ref().get_ref().metadata()?.len() == size)
}

/// Secret en clair dans un journal existant (issue #26) : purger le fichier et révoquer.
pub fn logs_secret_check(s: &Services) -> DoctorCheck {
    const ID: &str = "logs_secrets";
    const LABEL: &str = "Aucun secret dans les journaux";
    let dir = s.platform.dirs.logs();
    let mut leaks: Vec<String> = Vec::new();

    let mut errors = 0;
    let mut complete = 0;
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(_) => {
            return DoctorCheck::fail(
                ID,
                LABEL,
                incomplete(false, 1),
                Some("vérifier le dossier des journaux".into()),
            );
        }
    };
    for entry in entries {
        let Ok(e) = entry else {
            errors += 1;
            continue;
        };
        let name = e.file_name().to_string_lossy().into_owned();
        if !(name.ends_with(".log") || name.ends_with(".jsonl")) {
            continue;
        }
        let mut kinds = Vec::new();
        if e.file_type().is_ok_and(|t| t.is_file())
            && matches!(scan_log(&e.path(), &mut kinds), Ok(true))
        {
            complete += 1;
        } else {
            errors += 1;
        }
        if !kinds.is_empty() {
            leaks.push(format!(
                "{} ({})",
                penelope_observe::redact(&name),
                kinds.join(", ")
            ));
        }
    }
    if errors > 0 && leaks.is_empty() {
        return DoctorCheck::fail(
            ID,
            LABEL,
            incomplete(complete > 0, errors),
            Some("vérifier les accès, l'encodage et la limite de 64 Mio par journal".into()),
        );
    }
    if leaks.is_empty() {
        return DoctorCheck::ok(ID, LABEL, format!("{} vérifié", dir.display()));
    }
    if errors > 0 {
        leaks.push(incomplete(true, errors));
    }
    let telegram = leaks
        .iter()
        .any(|l| l.contains("telegram") || l.contains("enregistré"));
    DoctorCheck::fail(
        ID,
        LABEL,
        format!(
            "secret en clair dans : {}. Le considérer comme exposé{}",
            leaks.join(" ; "),
            if telegram {
                " : révoquer le jeton du bot (@BotFather, /revoke) puis `penelope secret set telegram_bot_token`"
            } else {
                " et le renouveler"
            }
        ),
        Some(format!("vider les fichiers concernés, par exemple : : > {}/daemon.err.log", dir.display())),
    )
    .critical()
}
