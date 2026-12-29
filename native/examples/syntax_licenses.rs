//! Regenerate after updating two-face:
//! cargo run --locked --quiet --example syntax_licenses > syntax-licenses.txt
use std::collections::BTreeMap;
fn main() {
    let licenses = two_face::acknowledgement::listing();
    println!(
        "Bundled syntax definitions\n{}\n",
        two_face::acknowledgement::url()
    );
    let mut by_license = BTreeMap::<String, Vec<_>>::new();
    for license in licenses.for_syntaxes() {
        if license.needs_acknowledgement() {
            let text = license
                .text
                .lines()
                .map(str::trim_end)
                .collect::<Vec<_>>()
                .join("\n");
            by_license
                .entry(text)
                .or_default()
                .push(license.rel_path.to_string_lossy().replace('\\', "/"));
        }
    }
    for (index, (license, files)) in by_license.into_iter().enumerate() {
        if index > 0 {
            println!();
        }
        println!("{}\n{}", files.join("\n"), license.trim_end());
    }
}
