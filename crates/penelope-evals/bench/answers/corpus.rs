pub const TASKS: &str = include_str!("tasks.tsv");

pub fn expand(query: &str) -> String {
    let Some(family) = query.strip_prefix('@') else {
        return query.into();
    };
    let corpus: serde_json::Value = serde_json::from_str(include_str!("memory.json")).unwrap();
    let question = corpus["questions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row[1] == family)
        .unwrap()[2]
        .as_str()
        .unwrap();
    let notes = corpus["facts"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|fact| fact.as_array().unwrap().iter().skip(2))
        .map(|v| v.as_str().unwrap())
        .collect::<Vec<_>>()
        .join(". ");
    format!("Dernière valeur de {question} ? {notes}")
}
