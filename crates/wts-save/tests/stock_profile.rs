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
