use penelope_companion::device::permitted;
use serde_json::Value;
use std::io::Read;
pub fn check() -> anyhow::Result<()> {
    let envelope: Value = serde_json::from_reader(std::io::stdin().take(270000))?;
    anyhow::ensure!(permitted(&envelope), "accès refusé");
    Ok(())
}
