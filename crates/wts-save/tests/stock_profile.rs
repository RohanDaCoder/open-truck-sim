//! Checks on a stock profile copied from a player's install (`OTS_TEST_PROFILE=<profile folder>`;
//! skipped when unset). Nothing is written to the folder.
use wts_save::game::{DeliveryResult, GameSave};
use wts_save::profile::Profile;

/// The job's delivery_log entry carries the job's own fields (save-delivery.md 2) and appends as a
/// counted delivery.
#[test]
fn job_log_entry_reads_the_job() {
    let Ok(dir) = std::env::var("OTS_TEST_PROFILE") else { return };
    let mut g: GameSave = Profile::open(std::path::Path::new(&dir)).unwrap().load_game("autosave").unwrap();
    let r = DeliveryResult { xp: 120, pay: 877, pay_before: 900, cargo_damage: 0.0125, parking: 1, teleported: false };
    let Some(e) = g.job_log_entry(&r).unwrap() else { return };
    let p = &e.0;
    println!("{p:?}");
    assert_eq!(p.len(), 24);
    assert!(p[1].starts_with("company.volatile.") && p[2].starts_with("company.volatile."));
    assert!(p[3].starts_with("cargo."));
    assert_eq!((p[4].as_str(), p[5].as_str(), p[7].as_str(), p[13].as_str()), ("120", "877", "0.013", "900"));
    assert!(p[16].starts_with("vehicle."), "truck id {}", p[16]);
    assert!(["quick", "compn"].contains(&p[18].as_str()));
    assert_eq!(p[12], if p[18] == "quick" { "1" } else { "0" });
    assert!(p[22].contains('.'));
    let before = g.summary().unwrap();
    assert!(g.add_delivery_log_entry(e.0.clone(), true).unwrap());
    assert!(g.finish_delivered_job(false).unwrap());
    assert!(g.summary().unwrap().job.is_none() && before.job.is_some());
}

fn copy_dir(a: &std::path::Path, b: &std::path::Path) {
    std::fs::create_dir_all(b).unwrap();
    for e in std::fs::read_dir(a).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() { copy_dir(&e.path(), &b.join(e.file_name())) } else { std::fs::copy(e.path(), b.join(e.file_name())).unwrap(); }
    }
}

/// A save written over an older slot takes its info.sii from the source save (dependencies,
/// explored ratio; save-delivery.md 10.5) and mirrors the game's counts (save-format.md 1.5).
#[test]
fn info_sii_comes_from_the_source_and_mirrors_the_save() {
    let Ok(dir) = std::env::var("OTS_TEST_PROFILE") else { return };
    let tmp = std::env::temp_dir().join(format!("ots_info_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copy_dir(std::path::Path::new(&dir), &tmp);
    let p = Profile::open(&tmp).unwrap();
    let mut g = p.load_game("autosave").unwrap();
    let info = |slot: &str| {
        let d = wts_save::container::decode(&std::fs::read(tmp.join("save").join(slot).join("info.sii")).unwrap()).unwrap();
        String::from_utf8_lossy(&d.bytes).lines().map(|l| l.trim().to_string()).filter(|l| l.starts_with("info_explored_ratio") || l.starts_with("info_visited_cities") || l.starts_with("dependencies:")).collect::<Vec<_>>()
    };
    let src = info("autosave");
    g.finish_delivered_job(false).unwrap();
    // An older slot (another autosave) is overwritten: its own info.sii must not leak through.
    let target = p.saves().iter().map(|s| s.slot.clone()).find(|s| s != "autosave").unwrap_or_else(|| "autosave_drive_9".into());
    p.write_game(&target, "autosave", &g, "", 1).unwrap();
    let out = info(&target);
    let ratio = |v: &[String]| v.iter().find(|l| l.starts_with("info_explored_ratio")).cloned();
    assert_eq!(ratio(&out), ratio(&src));
    let visited = g.info_counts().unwrap()[0];
    if let Some(v) = visited {
        assert!(out.contains(&format!("info_visited_cities: {v}")), "{out:?}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
