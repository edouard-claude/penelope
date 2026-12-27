//! Contrat Apple généré à la compilation des applications.
#![forbid(unsafe_code)]
use penelope_companion::device::Method;

fn swift_name(m: Method) -> String {
    let mut s = format!("{m:?}");
    s[..1].make_ascii_lowercase();
    s
}

fn main() {
    println!("// Généré par penelope-companion. Modifier la table Rust dans device.rs.");
    println!("enum DeviceMethod: String {{");
    for &m in Method::ALL {
        println!("  case {} = {:?}", swift_name(m), m.wire());
    }
    println!("\n  var limited: Bool {{ !biometricReason.isEmpty }}");
    for name in ["biometricReason", "grant"] {
        println!("\n  var {name}: String {{\n    switch self {{");
        for &m in Method::ALL {
            let value = if name == "grant" {
                m.grant()
            } else {
                m.biometric_reason()
            };
            println!("    case .{}: return {value:?}", swift_name(m));
        }
        println!("    }}\n  }}");
    }
    println!("}}");
}
