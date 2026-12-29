//! Phrase du propriétaire derrière un candidat (issue #245).
//!
//! « Retiens que nos réunions d'équipe ont lieu le mardi matin à 9 h » devenait un
//! candidat d'origine `agent` dès que l'agent le notait sans recopier la phrase mot pour
//! mot : le tri le jugeait « ni dit ni confirmé par le propriétaire » et le fait se
//! perdait. Ici, un recouvrement déterministe retrouve la phrase du message du
//! propriétaire que le candidat reprend, même reformulé à la troisième personne.
//!
//! Le recouvrement se mesure sur les mots pleins (mots vides, pronoms et verbes de
//! mémorisation retirés, accents et pluriels ramenés) :
//!
//! ```text
//!   phrase du propriétaire ─► mots P        candidat ─► mots C
//!   retenue si  |P ∩ C| ≥ 3,  |P ∩ C| / |P| ≥ 0,75,  |P ∩ C| / |C| ≥ 0,7
//!               et même polarité (négation présente des deux côtés ou d'aucun)
//! ```
//!
//! Le premier seuil exige que la phrase soit presque entière dans le candidat, le second
//! qu'il n'y ajoute pas une déduction de l'agent. La mesure ne porte que sur le texte que
//! l'appelant lui donne : c'est à lui de n'y mettre que les messages du propriétaire du
//! tour, jamais un résultat d'outil ni un contenu transféré.

use std::collections::BTreeSet;

/// Mots pleins communs minimum entre la phrase et le candidat.
pub const MIN_SHARED: usize = 3;
/// Part des mots de la phrase du propriétaire retrouvés dans le candidat.
pub const MIN_OWNER_COVERAGE: f64 = 0.75;
/// Part des mots du candidat venus de la phrase du propriétaire.
pub const MIN_CANDIDATE_COVERAGE: f64 = 0.7;

/// Mots sans contenu propre : articles, pronoms, auxiliaires, formules de mémorisation
/// (« retiens que », « note bien ») et les noms que l'agent donne au propriétaire.
const STOP: &[&str] = &[
    "les",
    "des",
    "une",
    "aux",
    "que",
    "qui",
    "quoi",
    "dont",
    "pour",
    "par",
    "dans",
    "sur",
    "avec",
    "chez",
    "vers",
    "mais",
    "donc",
    "car",
    "est",
    "sont",
    "ont",
    "etait",
    "sera",
    "etre",
    "avoir",
    "fait",
    "faire",
    "nos",
    "vos",
    "mes",
    "tes",
    "ses",
    "notre",
    "votre",
    "leur",
    "leurs",
    "mon",
    "ton",
    "son",
    "moi",
    "toi",
    "lui",
    "elle",
    "eux",
    "nous",
    "vous",
    "ils",
    "elles",
    "cela",
    "ceci",
    "cette",
    "ces",
    "tout",
    "tous",
    "toute",
    "toutes",
    "bien",
    "aussi",
    "retien",
    "retenir",
    "retenu",
    "note",
    "noter",
    "souvien",
    "souvenir",
    "rappelle",
    "rappel",
    "oublie",
    "oublier",
    "proprietaire",
    "utilisateur",
    "desormai",
    "stp",
    "merci",
];

/// Marques de négation : une phrase niée et son contraire ne se recouvrent pas.
const NEGATION: &[&str] = &[
    "pas", "jamais", "aucun", "aucune", "rien", "non", "sans", "ni",
];

fn fold(c: char) -> char {
    match c {
        'à' | 'â' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' => 'i',
        'ô' | 'ö' => 'o',
        'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        c => c,
    }
}

/// Mots d'un texte, minuscules et sans accents ; lettres et chiffres collés (« 9h »)
/// sont séparés.
fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut digit = false;
    for c in text.to_lowercase().chars().map(fold) {
        if c.is_alphanumeric() {
            if !cur.is_empty() && c.is_ascii_digit() != digit {
                out.push(std::mem::take(&mut cur));
            }
            digit = c.is_ascii_digit();
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Pluriel ramené au singulier, grossièrement mais des deux côtés pareil.
fn stem(w: &str) -> String {
    if w.chars().count() > 3 && (w.ends_with('s') || w.ends_with('x')) {
        w[..w.len() - 1].to_string()
    } else {
        w.to_string()
    }
}

/// Mots pleins et polarité (vrai si le texte porte une négation).
fn content(text: &str) -> (BTreeSet<String>, bool) {
    let mut words = BTreeSet::new();
    let mut negated = false;
    for t in tokens(text) {
        if NEGATION.contains(&t.as_str()) {
            negated = true;
            continue;
        }
        let digits = t.chars().all(|c| c.is_ascii_digit());
        if !digits && t.chars().count() < 3 {
            continue;
        }
        let s = stem(&t);
        if STOP.contains(&s.as_str()) || STOP.contains(&t.as_str()) {
            continue;
        }
        words.insert(s);
    }
    (words, negated)
}

/// Phrases d'un message : fins de phrase, points-virgules, deux-points et retours à la
/// ligne. Le préambule `<contexte>` du tour n'en est pas une, ni la mention que la
/// passerelle met en tête d'un vocal transcrit (« (message vocal transcrit ; réponds en
/// vocal…) », issue #285) : ses mots diluaient la première phrase dictée.
fn owner_body(message: &str) -> &str {
    let body = match message.split_once("</contexte>") {
        Some((head, rest)) if head.starts_with("<contexte>") => rest,
        _ => message,
    };
    let body = body.trim_start();
    match body.strip_prefix("(message vocal transcrit") {
        Some(rest) => rest.find(')').map_or(rest, |i| &rest[i + 1..]),
        None => body,
    }
}

fn sentences(message: &str) -> impl Iterator<Item = &str> {
    owner_body(message)
        .split(['.', '!', '?', ';', ':', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Formules qui demandent de retenir ce qui suit. La négation de « n'oublie pas que »
/// porte sur l'oubli, jamais sur le fait.
const FORMULAS: &[&str] = &[
    "retiens que ",
    "retiens qu'",
    "retiens : ",
    "retiens ",
    "note que ",
    "note qu'",
    "note : ",
    "note ",
    "souviens-toi que ",
    "souviens-toi qu'",
    "n'oublie pas que ",
    "n'oublie pas qu'",
    "je confirme que ",
    "je confirme qu'",
];

fn strip_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &text[prefix.len()..])
}

/// Espaces (insécables comprises), apostrophes et point final ramenés à une forme.
fn normalized(text: &str) -> String {
    text.trim()
        .trim_end_matches('.')
        .replace('’', "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Le fait d'une phrase déjà normalisée, sans « oui, » ni formule de mémorisation.
fn fact_of(sentence: &str) -> &str {
    let said = strip_ci(sentence, "oui, ").unwrap_or(sentence);
    FORMULAS
        .iter()
        .find_map(|f| strip_ci(said, f))
        .unwrap_or(said)
}

/// Même texte, à la casse près de la première lettre : la note commence une phrase là
/// où le fait suivait « que ».
fn same_statement(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (a.chars(), b.chars());
    let first = |c: Option<char>| c.map(|c| c.to_lowercase().to_string());
    first(a.next()) == first(b.next()) && a.as_str() == b.as_str()
}

/// Après une lecture externe, le recouvrement de #245 serait trop permissif.
/// Conserver l'ordre des mots, les valeurs, la ponctuation interne (courriels,
/// chemins) et les négations. Seules la formule de mémorisation, la première lettre et
/// la reprise à la troisième personne (« nos », « je préfère ») peuvent varier.
pub fn confirmed_statement(candidate: &str, message: &str) -> Option<String> {
    let note = normalized(candidate);
    if note.is_empty() || note.eq_ignore_ascii_case("oui") {
        return None;
    }
    owner_body(message)
        .lines()
        .flat_map(|line| line.split(". "))
        .map(str::trim)
        .find(|line| {
            let sentence = normalized(line);
            let fact = fact_of(&sentence);
            if same_statement(fact, &note) {
                return true;
            }
            if let Some(wish) = strip_ci(fact, "je ").filter(|w| w.starts_with("préfère ")) {
                return same_statement(wish, &note);
            }
            let Some((determiner, rest)) = fact.split_once(' ') else {
                return false;
            };
            let Some((article, rest_note)) = note.split_once(' ') else {
                return false;
            };
            let matches = match determiner.to_lowercase().as_str() {
                "nos" | "mes" => article.eq_ignore_ascii_case("les"),
                "ma" => article.eq_ignore_ascii_case("la"),
                "mon" => article.eq_ignore_ascii_case("le"),
                _ => false,
            };
            matches && rest == rest_note
        })
        .map(String::from)
}

/// Recouvrement d'une phrase du propriétaire par un candidat : la part de la phrase
/// retrouvée, ou `None` si les seuils ne sont pas tenus.
fn overlap(sentence: &str, candidate: &(BTreeSet<String>, bool)) -> Option<f64> {
    let (owner, owner_neg) = content(fact_of(&normalized(sentence)));
    let (cand, cand_neg) = candidate;
    if owner.is_empty() || cand.is_empty() || owner_neg != *cand_neg {
        return None;
    }
    let shared = owner.intersection(cand).count();
    let owner_cov = shared as f64 / owner.len() as f64;
    let cand_cov = shared as f64 / cand.len() as f64;
    (shared >= MIN_SHARED && owner_cov >= MIN_OWNER_COVERAGE && cand_cov >= MIN_CANDIDATE_COVERAGE)
        .then_some(owner_cov)
}

/// Phrase de `message` que `candidate` reprend, si le recouvrement est fort : la
/// meilleure, recopiée telle que le propriétaire l'a écrite.
pub fn owner_statement(candidate: &str, message: &str) -> Option<String> {
    let cand = content(candidate);
    sentences(message)
        .filter_map(|s| overlap(s, &cand).map(|score| (score, s)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, s)| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEETINGS: &str = "Retiens que nos réunions d'équipe ont lieu le mardi matin à 9 h.";

    /// Le cas de la passe réelle : l'agent reformule et ajoute le fuseau.
    #[test]
    fn a_reworded_owner_fact_is_found() {
        for c in [
            "Les réunions d'équipe ont lieu le mardi matin à 9 h (fuseau Indian/Reunion).",
            "Les réunions d'équipe ont lieu le mardi matin à 9h.",
            "Réunions d'équipe : mardi matin, 9 h.",
        ] {
            assert_eq!(
                owner_statement(c, MEETINGS).as_deref(),
                Some("Retiens que nos réunions d'équipe ont lieu le mardi matin à 9 h"),
                "{c}"
            );
        }
    }

    /// Troisième personne, négation des deux côtés, préambule du tour ignoré.
    #[test]
    fn a_third_person_rule_matches_its_sentence() {
        let m = "<contexte>\nDate et heure : jeudi.\n</contexte>\n\nretiens que je veux mes \
                 devis en PDF, jamais en Word ; et note ceci : relance les clients le mardi";
        assert_eq!(
            owner_statement("Le propriétaire veut ses devis en PDF, jamais en Word.", m).as_deref(),
            Some("retiens que je veux mes devis en PDF, jamais en Word")
        );
    }

    /// Un vocal transcrit (issue #285) : la mention de la passerelle n'est pas une phrase
    /// du propriétaire, avec ou sans la consigne de répondre en vocal.
    #[test]
    fn a_transcribed_voice_message_starts_after_its_preamble() {
        let said = "La fille a piano le samedi de 8h à 9h.";
        for m in [
            "(message vocal transcrit ; réponds en vocal avec `send_voice` si la réponse s'y \
             prête) Retiens que ma fille a piano le samedi de 8h à 9h.",
            "(message vocal transcrit) Retiens que ma fille a piano le samedi de 8h à 9h.",
        ] {
            assert_eq!(
                owner_statement(said, m).as_deref(),
                Some("Retiens que ma fille a piano le samedi de 8h à 9h"),
                "{m}"
            );
        }
    }

    /// Ce qui doit rester à l'agent : une déduction, une phrase niée ou retournée, un
    /// sujet voisin, un texte trop court pour prouver quoi que ce soit.
    #[test]
    fn an_agent_inference_is_not_the_owners_word() {
        for c in [
            "Le propriétaire n'est pas disponible le mardi matin.",
            "Les réunions d'équipe n'ont pas lieu le mardi matin à 9 h.",
            "Les réunions d'équipe ont lieu le mardi matin à 9 h, donc aucun rendez-vous \
             client ne se prend le mardi avant midi.",
            "Les réunions d'équipe ont lieu le mardi matin à 9 h, donc le propriétaire est \
             indisponible avant midi.",
            "Les réunions de direction ont lieu le jeudi après-midi.",
            "Mardi.",
        ] {
            assert_eq!(owner_statement(c, MEETINGS), None, "{c}");
        }
        assert_eq!(owner_statement("Les réunions ont lieu le mardi.", ""), None);
    }

    /// La note commence une phrase, le fait suit une formule : seule la première lettre
    /// change (#542).
    #[test]
    fn a_confirmed_fact_may_start_with_a_capital_after_any_formula() {
        let note = "Le bureau ferme à 17 h";
        for said in [
            "Retiens que le bureau ferme à 17 h",
            "Oui, retiens que le bureau ferme à 17 h.",
            "souviens-toi que le bureau ferme à 17 h",
            "N'oublie pas que le bureau ferme à 17 h.",
            "N’oublie pas que le bureau ferme à 17 h.",
            "Retiens : le bureau ferme à 17 h",
            "Note\u{a0}: le bureau ferme à 17\u{a0}h",
        ] {
            assert_eq!(
                confirmed_statement(note, said).as_deref(),
                Some(said),
                "{said}"
            );
        }
        for said in [
            "Je préfère le thé au café.",
            "Retiens que je préfère le thé au café",
        ] {
            assert!(
                confirmed_statement("Préfère le thé au café", said).is_some(),
                "{said}"
            );
        }
        assert!(
            confirmed_statement(
                "Il ferme à 17 h",
                "Souviens-toi qu’il ferme à 17 h, le lundi.\nRetiens qu'il ferme à 17 h."
            )
            .is_some()
        );
    }

    #[test]
    fn a_changed_value_negation_or_address_is_never_confirmed() {
        for (note, said) in [
            (
                "Le bureau ferme à 18 h",
                "Retiens que le bureau ferme à 17 h",
            ),
            (
                "Le bureau ne ferme pas à 17 h",
                "N'oublie pas que le bureau ferme à 17 h",
            ),
            (
                "Le bureau ferme à 17 h",
                "N'oublie pas que le bureau ne ferme pas à 17 h",
            ),
            (
                "Le bureau ferme à 17 h",
                "Ne retiens pas que le bureau ferme à 17 h",
            ),
            (
                "À 17 h le bureau ferme",
                "Retiens que le bureau ferme à 17 h",
            ),
            (
                "Écrire à A@exemple.test",
                "Retiens : écrire à a@exemple.test",
            ),
            (
                "Écrire à b@exemple.test",
                "Retiens : écrire à a@exemple.test",
            ),
            ("Préfère le café au thé", "Je préfère le thé au café"),
            ("Préfère le thé", "Je ne préfère pas le thé"),
            ("Le bureau ferme à 17 h", "Le bureau ferme à 17 h ?"),
        ] {
            assert_eq!(confirmed_statement(note, said), None, "{note} / {said}");
        }
    }

    /// La négation de la formule ne nie pas le fait, celle du fait compte toujours.
    #[test]
    fn do_not_forget_is_not_a_negation() {
        for said in [
            "N'oublie pas que nos réunions d'équipe ont lieu le mardi matin à 9 h.",
            "N’oublie pas que nos réunions d’équipe ont lieu le mardi matin à 9 h.",
        ] {
            assert!(owner_statement("Réunions d'équipe le mardi matin, 9 h", said).is_some());
            assert!(
                owner_statement("Pas de réunions d'équipe le mardi matin à 9 h", said).is_none()
            );
        }
    }
}
