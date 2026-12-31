use serde_json::Value;
/// Chemin simplifié : `a.b[0].c`, avec `$.` optionnel en tête.
pub fn json_path(root: &Value, path: &str) -> Option<Value> {
    let p = path.trim_start_matches("$.").trim_start_matches('$');
    let mut cur = root;
    for raw in p.split('.') {
        if raw.is_empty() {
            continue;
        }
        let (name, indices) = split_indices(raw);
        if !name.is_empty() {
            cur = cur.get(name)?;
        }
        for i in indices {
            cur = cur.get(i)?;
        }
    }
    Some(cur.clone())
}

fn split_indices(seg: &str) -> (&str, Vec<usize>) {
    let Some(start) = seg.find('[') else {
        return (seg, Vec::new());
    };
    let name = &seg[..start];
    let mut idx = Vec::new();
    let mut rest = &seg[start..];
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']') else {
            break;
        };
        if let Ok(n) = rest[open + 1..open + close].parse::<usize>() {
            idx.push(n);
        }
        rest = &rest[open + close + 1..];
    }
    (name, idx)
}
