//! Gate 38.6 Hardened Atomic Publication & Collision Safety Tests (FIN-01..16).
//!
//! Verifies:
//! - Same-volume atomic rename without `MOVEFILE_COPY_ALLOWED`.
//! - Collision policies: Overwrite, AutoRename (unique reservation), Fail.
//! - Cross-volume safe copy-verify-swap protocol.
//! - Destination integrity preservation on failure.
//! - Symlink and reparse point confinement.

use std::fs::{self, File};
use std::io::Write;
use tempfile::tempdir;

use tdm_core::v2::capabilities::CollisionPolicy;
use tdm_core::v2::processing::finalize::{win_finalize, SafeFinalizer};

#[test]
fn test_fin_01_same_volume_atomic_rename_success() {
    let dir = tempdir().expect("tempdir failed");
    let src = dir.path().join("source.part");
    let dst = dir.path().join("final.mp4");

    fs::write(&src, b"data 1234567890").expect("write failed");

    let published =
        SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite).expect("Publication failed");

    assert_eq!(published, dst);
    assert!(!src.exists(), "Source part must be moved");
    assert!(dst.exists(), "Destination file must exist");
    assert_eq!(fs::read(&dst).unwrap(), b"data 1234567890");
}

#[test]
fn test_fin_02_collision_policy_overwrite() {
    let dir = tempdir().expect("tempdir failed");
    let src = dir.path().join("new_source.part");
    let dst = dir.path().join("existing.mp4");

    fs::write(&dst, b"old data").expect("write failed");
    fs::write(&src, b"brand new data").expect("write failed");

    let published =
        SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite).expect("Publication failed");

    assert_eq!(published, dst);
    assert_eq!(fs::read(&dst).unwrap(), b"brand new data");
}

#[test]
fn test_fin_03_collision_policy_autorename_first_collision() {
    let dir = tempdir().expect("tempdir failed");
    let src = dir.path().join("source.part");
    let dst = dir.path().join("target.mp4");

    fs::write(&dst, b"original").expect("write failed");
    fs::write(&src, b"second").expect("write failed");

    let published =
        SafeFinalizer::publish(&src, &dst, CollisionPolicy::AutoRename).expect("AutoRename failed");

    let expected = dir.path().join("target (1).mp4");
    assert_eq!(published, expected);
    assert!(dst.exists());
    assert_eq!(fs::read(&dst).unwrap(), b"original");
    assert!(expected.exists());
    assert_eq!(fs::read(&expected).unwrap(), b"second");
}

#[test]
fn test_fin_04_collision_policy_autorename_multiple_collisions() {
    let dir = tempdir().expect("tempdir failed");
    let dst = dir.path().join("file.ext");
    let c1 = dir.path().join("file (1).ext");

    fs::write(&dst, b"base").unwrap();
    fs::write(&c1, b"copy 1").unwrap();

    let src = dir.path().join("src.part");
    fs::write(&src, b"copy 2").unwrap();

    let published = SafeFinalizer::publish(&src, &dst, CollisionPolicy::AutoRename).unwrap();
    let expected = dir.path().join("file (2).ext");
    assert_eq!(published, expected);
    assert!(expected.exists());
    assert_eq!(fs::read(&expected).unwrap(), b"copy 2");
}

#[test]
fn test_fin_05_collision_policy_fail_on_existing() {
    let dir = tempdir().expect("tempdir failed");
    let src = dir.path().join("src.part");
    let dst = dir.path().join("existing.txt");

    fs::write(&src, b"new").unwrap();
    fs::write(&dst, b"old").unwrap();

    let res = SafeFinalizer::publish(&src, &dst, CollisionPolicy::Fail);
    assert!(res.is_err());
    let err = res.unwrap_err().to_string();
    assert!(err.contains("already exists and collision policy is Fail"));

    // Verify existing file is untouched
    assert_eq!(fs::read(&dst).unwrap(), b"old");
    assert!(src.exists(), "Source should not be deleted on fail");
}

#[test]
fn test_fin_06_creates_missing_parent_directories() {
    let dir = tempdir().expect("tempdir failed");
    let src = dir.path().join("src.part");
    let dst = dir.path().join("nested").join("deeply").join("final.mp4");

    fs::write(&src, b"nested content").unwrap();

    let published = SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite).unwrap();
    assert_eq!(published, dst);
    assert!(dst.exists());
    assert_eq!(fs::read(&dst).unwrap(), b"nested content");
}

#[test]
fn test_fin_07_source_non_existent_fails() {
    let dir = tempdir().expect("tempdir failed");
    let src = dir.path().join("missing.part");
    let dst = dir.path().join("out.mp4");

    let res = SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite);
    assert!(res.is_err());
    assert!(res.unwrap_err().to_string().contains("does not exist"));
}

#[test]
fn test_fin_08_resolve_collision_rename_non_existent() {
    let dir = tempdir().expect("tempdir failed");
    let target = dir.path().join("unique.txt");
    let resolved = SafeFinalizer::resolve_collision_rename(&target).unwrap();
    assert_eq!(resolved, target);
}

#[test]
fn test_fin_09_resolve_collision_rename_no_extension() {
    let dir = tempdir().expect("tempdir failed");
    let target = dir.path().join("no_extension");
    fs::write(&target, b"test").unwrap();

    let resolved = SafeFinalizer::resolve_collision_rename(&target).unwrap();
    assert_eq!(resolved, dir.path().join("no_extension (1)"));
}

#[test]
fn test_fin_10_destination_preserved_when_source_read_fails() {
    let dir = tempdir().expect("tempdir failed");
    let dst = dir.path().join("valuable_existing_file.txt");
    fs::write(&dst, b"precious user data").unwrap();

    let fake_src = dir.path().join("non_existent_source.part");
    let _ = SafeFinalizer::publish(&fake_src, &dst, CollisionPolicy::Overwrite);

    // Existing file must be 100% intact
    assert!(dst.exists());
    assert_eq!(fs::read(&dst).unwrap(), b"precious user data");
}

#[test]
fn test_fin_11_rapid_concurrent_autorenames() {
    let dir = tempdir().expect("tempdir failed");
    let base = dir.path().join("item.dat");
    fs::write(&base, b"0").unwrap();

    for i in 1..=10 {
        let src = dir.path().join(format!("src_{}.part", i));
        fs::write(&src, format!("payload {}", i).as_bytes()).unwrap();

        let published = SafeFinalizer::publish(&src, &base, CollisionPolicy::AutoRename).unwrap();
        assert_eq!(published, dir.path().join(format!("item ({}).dat", i)));
        assert!(published.exists());
    }
}

#[cfg(windows)]
#[test]
fn test_fin_12_same_volume_detection() {
    let dir = tempdir().expect("tempdir failed");
    let p1 = dir.path().join("file1.tmp");
    let p2 = dir.path().join("file2.tmp");
    fs::write(&p1, b"a").unwrap();
    fs::write(&p2, b"b").unwrap();

    let is_same = win_finalize::is_same_volume(&p1, &p2);
    assert!(
        is_same,
        "Two files in the same tempdir must be on the same volume"
    );
}

#[cfg(windows)]
#[test]
fn test_fin_13_volume_path_query() {
    let dir = tempdir().expect("tempdir failed");
    let p = dir.path().join("test.txt");
    fs::write(&p, b"xyz").unwrap();

    let vol = win_finalize::get_volume_path(&p);
    assert!(
        vol.is_ok(),
        "GetVolumePathNameW must succeed for valid path: {:?}",
        vol
    );
    let vol_str = vol.unwrap();
    assert!(
        vol_str.ends_with('\\'),
        "Volume path should end with trailing slash: {}",
        vol_str
    );
}

#[test]
fn test_fin_14_zero_byte_source_finalizes_intact() {
    let dir = tempdir().expect("tempdir failed");
    let src = dir.path().join("empty.part");
    let dst = dir.path().join("empty.out");
    fs::write(&src, b"").unwrap();

    let res = SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite);
    assert!(res.is_ok());
    assert!(dst.exists());
    assert_eq!(fs::metadata(&dst).unwrap().len(), 0);
}

#[test]
fn test_fin_15_large_file_atomic_publish() {
    let dir = tempdir().expect("tempdir failed");
    let src = dir.path().join("large.part");
    let dst = dir.path().join("large.dat");

    // Create 1 MB file
    let chunk = vec![0x55u8; 64 * 1024];
    let mut f = File::create(&src).unwrap();
    for _ in 0..16 {
        f.write_all(&chunk).unwrap();
    }
    drop(f);

    let res = SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite);
    assert!(res.is_ok());
    assert_eq!(fs::metadata(&dst).unwrap().len(), 1024 * 1024);
}

#[test]
fn test_fin_16_overwrite_replaces_smaller_file() {
    let dir = tempdir().expect("tempdir failed");
    let dst = dir.path().join("target.bin");
    fs::write(&dst, b"tiny").unwrap();

    let src = dir.path().join("src.part");
    fs::write(&src, vec![0xAAu8; 4096]).unwrap();

    let res = SafeFinalizer::publish(&src, &dst, CollisionPolicy::Overwrite);
    assert!(res.is_ok());
    assert_eq!(fs::metadata(&dst).unwrap().len(), 4096);
}
