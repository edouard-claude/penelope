//! #146 : les sondes Python et Node, jusqu'à la commande qui pose ce qui manque.

use super::*;

#[tokio::test]
async fn python_and_node_packages_are_probed() {
    let missing = missing_for(&[
        "pip:penelope_module_absent_xyz".into(),
        "npm:penelope-paquet-absent-xyz".into(),
    ])
    .await;
    assert_eq!(missing.len(), 2, "{missing:?}");
    assert_eq!(missing[0].requirement, "npm:penelope-paquet-absent-xyz");
    assert!(
        missing[0]
            .how
            .starts_with("npm install -g penelope-paquet-absent-xyz"),
        "{:?}",
        missing[0]
    );
    assert!(
        missing[1]
            .how
            .starts_with("pip install penelope_module_absent_xyz"),
        "{:?}",
        missing[1]
    );

    assert!(!external_module("../escape"));
    assert!(!external_module("package..module"));
    assert!(!in_path("penelope-binaire-absent-xyz"));
}

#[test]
fn detect_external_packages_without_importing_them() {
    let d = tempfile::tempdir().unwrap();
    let bin = d.path().join("bin/interpreter");
    let lib = d.path().join("lib/python3.13");
    let pkg = lib.join("site-packages/local");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(lib.join("json.py"), "").unwrap();
    std::fs::write(pkg.join("__init__.py"), "").unwrap();
    assert!(module_at(&bin, "json"));
    assert!(module_at(&bin, "local"));
    assert!(!module_at(&bin, "absent"));
}
