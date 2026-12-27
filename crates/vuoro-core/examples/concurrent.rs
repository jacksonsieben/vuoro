// Repro: the engine's enumeration and the window's list racing at startup.
fn main() {
    let a = std::thread::spawn(|| {
        let m = vuoro_core::monitor::Monitors::new();
        format!("engine sees ASUS: {}", m.has("AUS:XG27AQDMGR:TCLMTF153003"))
    });
    let b = std::thread::spawn(|| {
        vuoro_core::monitor::list(true)
            .iter()
            .map(|m| format!("{} ddc={}", m.name, m.ddc))
            .collect::<Vec<_>>()
            .join(", ")
    });
    println!("{}\nwindow: {}", a.join().unwrap(), b.join().unwrap());
}
