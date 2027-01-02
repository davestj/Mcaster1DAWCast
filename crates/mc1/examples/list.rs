// SPDX-License-Identifier: GPL-3.0-or-later
//! Writes down every effect with its knobs.

fn main() {
    for a in mc1::all() {
        println!("{} | {} | {:?} | {} presets{}", a.id, a.name, a.kind, a.presets.len(), if a.keyed.is_some() { " | keyed" } else { "" });
        println!("    {}", a.params.iter().enumerate().map(|(n, p)| format!("{n} {} {}", p.name, p.unit.show(p.normal))).collect::<Vec<_>>().join("; "));
    }
}
