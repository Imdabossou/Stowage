//! Tests that need the Trash only run when STOWAGE_TEST_TRASH is set, together with
//! a throwaway XDG_DATA_HOME, so the real Trash is never touched.

use super::*;

fn dir() -> tempfile::TempDir {
    // Next to the build output: the same drive as the sandboxed Trash.
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-files");
    fs::create_dir_all(&base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

fn go(job: Job) -> Outcome {
    run(job, &Progress::default())
}

fn write(p: &Path, s: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}

fn names(d: &Path) -> Vec<String> {
    let mut v: Vec<_> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    v.sort();
    v
}

fn trash_sandbox() -> bool {
    std::env::var_os("STOWAGE_TEST_TRASH").is_some() && std::env::var_os("XDG_DATA_HOME").is_some()
}

#[test]
fn copies_a_tree_with_links_modes_and_dates() {
    let t = dir();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    write(&a.join("sub/x.txt"), "hello");
    symlink("missing-target", a.join("sub/link")).unwrap();
    fs::set_permissions(a.join("sub/x.txt"), fs::Permissions::from_mode(0o750)).unwrap();
    fs::set_permissions(a.join("sub"), fs::Permissions::from_mode(0o555)).unwrap();
    fs::create_dir(&b).unwrap();
    let out = go(Job::Copy { items: vec![a.clone()], dest: b.clone(), clash: None });
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let c = b.join("a/sub");
    assert_eq!(read(&c.join("x.txt")), "hello");
    assert_eq!(fs::read_link(c.join("link")).unwrap(), Path::new("missing-target"));
    let (m, n) = (fs::metadata(a.join("sub/x.txt")).unwrap(), fs::metadata(c.join("x.txt")).unwrap());
    assert_eq!((m.mode(), m.modified().unwrap()), (n.mode(), n.modified().unwrap()));
    assert_eq!(fs::metadata(&c).unwrap().mode() & 0o777, 0o555);
    assert_eq!(names(&b), ["a"], "no temporary files left");
    for d in [a.join("sub"), c] {
        fs::set_permissions(d, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn a_clash_asks_first_and_changes_nothing() {
    let t = dir();
    let (a, d) = (t.path().join("f.txt"), t.path().join("d"));
    write(&a, "new");
    write(&d.join("f.txt"), "old");
    for moving in [false, true] {
        let (items, dest) = (vec![a.clone()], d.clone());
        let out = go(if moving { Job::Move { items, dest, clash: None } } else { Job::Copy { items, dest, clash: None } });
        assert_eq!(out.clashes.unwrap().1, ["f.txt"]);
        assert!(out.record.is_none());
        assert_eq!((read(&a), read(&d.join("f.txt"))), ("new".into(), "old".into()));
    }
}

#[test]
fn keep_both_and_skip_never_overwrite() {
    let t = dir();
    let (a, d) = (t.path().join("f.txt"), t.path().join("d"));
    write(&a, "new");
    write(&d.join("f.txt"), "old");
    go(Job::Copy { items: vec![a.clone()], dest: d.clone(), clash: Some(Clash::Skip) });
    assert_eq!(names(&d), ["f.txt"]);
    go(Job::Copy { items: vec![a.clone()], dest: d.clone(), clash: Some(Clash::KeepBoth) });
    assert_eq!((read(&d.join("f.txt")), read(&d.join("f (2).txt"))), ("old".into(), "new".into()));
    go(Job::Move { items: vec![a.clone()], dest: d.clone(), clash: Some(Clash::KeepBoth) });
    assert_eq!(read(&d.join("f (3).txt")), "new");
    assert!(!a.exists());
}

#[test]
fn same_names_from_different_folders_clash_with_each_other() {
    let t = dir();
    let (a, b, d) = (t.path().join("a/f"), t.path().join("b/f"), t.path().join("d"));
    write(&a, "1");
    write(&b, "2");
    fs::create_dir(&d).unwrap();
    let items = vec![a.clone(), b.clone()];
    let out = go(Job::Move { items: items.clone(), dest: d.clone(), clash: None });
    assert!(out.clashes.is_some() && a.exists() && b.exists());
    go(Job::Move { items, dest: d.clone(), clash: Some(Clash::KeepBoth) });
    assert_eq!((read(&d.join("f")), read(&d.join("f (2)"))), ("1".into(), "2".into()));
}

#[test]
fn copying_into_the_same_folder_duplicates() {
    let t = dir();
    let a = t.path().join("f.tar");
    write(&a, "x");
    let out = go(Job::Copy { items: vec![a.clone()], dest: t.path().into(), clash: None });
    assert_eq!(out.created, [fs::canonicalize(t.path()).unwrap().join("f (2).tar")]);
    let out = go(Job::Move { items: vec![a.clone()], dest: t.path().into(), clash: None });
    assert!(a.exists() && out.record.is_none());
}

#[test]
fn a_folder_cannot_go_inside_itself_even_through_a_link() {
    let t = dir();
    let a = t.path().join("a");
    fs::create_dir_all(a.join("b")).unwrap();
    symlink(&a, t.path().join("l")).unwrap();
    for dest in [a.clone(), a.join("b"), t.path().join("l/b")] {
        for moving in [false, true] {
            let (items, dest) = (vec![a.clone()], dest.clone());
            let out = go(if moving { Job::Move { items, dest, clash: None } } else { Job::Copy { items, dest, clash: None } });
            assert_eq!(out.errors.len(), 1);
        }
    }
    assert_eq!(names(&a), ["b"]);
}

#[test]
fn replace_refuses_the_folder_that_holds_the_source() {
    let t = dir();
    write(&t.path().join("x/x/keep"), "k");
    let out = go(Job::Copy { items: vec![t.path().join("x/x")], dest: t.path().into(), clash: Some(Clash::Replace) });
    assert_eq!(out.errors.len(), 1);
    assert_eq!(read(&t.path().join("x/x/keep")), "k");
}

#[test]
fn replace_refuses_a_hard_link_to_the_same_file() {
    let t = dir();
    let (a, d) = (t.path().join("f"), t.path().join("d"));
    write(&a, "k");
    fs::create_dir(&d).unwrap();
    fs::hard_link(&a, d.join("f")).unwrap();
    let out = go(Job::Move { items: vec![a.clone()], dest: d, clash: Some(Clash::Replace) });
    assert_eq!((out.errors.len(), read(&a)), (1, "k".into()));
}

#[test]
fn rename_never_replaces_and_rejects_bad_names() {
    let t = dir();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    write(&a, "1");
    write(&b, "2");
    for name in ["b", "", ".", "..", "x/y", "../up"] {
        let out = go(Job::Rename { from: a.clone(), name: name.into() });
        assert_eq!(out.errors.len(), 1, "{name:?}");
    }
    assert_eq!((read(&a), read(&b)), ("1".into(), "2".into()));
    let out = go(Job::Rename { from: a.clone(), name: "c".into() });
    go(Job::Undo(out.record.unwrap()));
    assert_eq!(read(&a), "1");
}

#[test]
fn undoing_a_move_will_not_replace_a_newer_file() {
    let t = dir();
    let (a, d) = (t.path().join("f"), t.path().join("d"));
    write(&a, "mine");
    fs::create_dir(&d).unwrap();
    let rec = go(Job::Move { items: vec![a.clone()], dest: d.clone(), clash: None }).record.unwrap();
    write(&a, "newer");
    let out = go(Job::Undo(rec));
    assert_eq!((out.errors.len(), read(&a), read(&d.join("f"))), (1, "newer".into(), "mine".into()));
    fs::remove_file(&a).unwrap();
    assert!(go(Job::Undo(out.record.unwrap())).errors.is_empty(), "a failed undo can be tried again");
    assert_eq!(read(&a), "mine");
}

#[test]
fn a_pipe_fails_cleanly_instead_of_hanging() {
    let t = dir();
    let (a, d) = (t.path().join("a"), t.path().join("d"));
    write(&a.join("f"), "x");
    fs::create_dir(&d).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(a.join("pipe")).status().unwrap().success());
    let out = go(Job::Copy { items: vec![a], dest: d.clone(), clash: None });
    assert_eq!(out.errors.len(), 1);
    assert!(names(&d).is_empty());
}

#[test]
fn cancelling_leaves_no_partial_copy() {
    let t = dir();
    let (a, d) = (t.path().join("a"), t.path().join("d"));
    write(&a, "x");
    fs::create_dir(&d).unwrap();
    let p = Progress::default();
    p.cancel();
    let out = run(Job::Copy { items: vec![a], dest: d.clone(), clash: None }, &p);
    assert!(out.cancelled && names(&d).is_empty());
}

/// /dev/shm is a different drive from the build folder on any normal Linux system.
#[test]
fn moves_to_another_drive_and_back() {
    let Ok(far) = tempfile::tempdir_in("/dev/shm") else { return };
    let t = dir();
    let a = t.path().join("a");
    write(&a.join("sub/f"), "data");
    symlink("sub/f", a.join("l")).unwrap();
    let out = go(Job::Move { items: vec![a.clone()], dest: far.path().into(), clash: None });
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert!(!a.exists());
    assert_eq!(read(&far.path().join("a/l")), "data");
    go(Job::Undo(out.record.unwrap()));
    assert_eq!((read(&a.join("sub/f")), names(far.path()).len()), ("data".into(), 0));
}

#[test]
fn a_changed_original_survives_a_move() {
    let t = dir();
    let f = t.path().join("f");
    write(&f, "one");
    let then = fs::symlink_metadata(&f).unwrap();
    write(&f, "edited since");
    assert!(matches!(remove_copied(vec![(f.clone(), then)]), (0, Some(_))));
    assert_eq!(read(&f), "edited since");
}

#[test]
fn trash_and_undo() {
    if !trash_sandbox() {
        return;
    }
    let t = dir();
    let (f, d, l) = (t.path().join("f ü%.txt"), t.path().join("d"), t.path().join("l"));
    write(&f, "x");
    write(&d.join("y"), "y");
    symlink(&d, &l).unwrap();
    let out = go(Job::Trash(vec![f.clone(), l.clone()]));
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert!(!exists(&f) && !exists(&l));
    assert_eq!(read(&d.join("y")), "y", "trashing a link leaves its target");
    go(Job::Undo(out.record.unwrap()));
    assert_eq!((read(&f), fs::read_link(&l).unwrap()), ("x".into(), d));
}

#[test]
fn trash_undo_restores_the_newest_of_the_same_name() {
    if !trash_sandbox() {
        return;
    }
    let t = dir();
    let f = t.path().join("f");
    write(&f, "first");
    go(Job::Trash(vec![f.clone()]));
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&f, "second");
    let out = go(Job::Trash(vec![f.clone()]));
    go(Job::Undo(out.record.unwrap()));
    assert_eq!(read(&f), "second");
}

#[test]
fn replace_can_be_undone() {
    if !trash_sandbox() {
        return;
    }
    let t = dir();
    for moving in [false, true] {
        let (a, d) = (t.path().join("f"), t.path().join(format!("d{moving}")));
        write(&a, "new");
        write(&d.join("f"), "old");
        let (items, dest, clash) = (vec![a.clone()], d.clone(), Some(Clash::Replace));
        let out = go(if moving { Job::Move { items, dest, clash } } else { Job::Copy { items, dest, clash } });
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!((read(&d.join("f")), a.exists()), ("new".into(), !moving));
        let undone = go(Job::Undo(out.record.unwrap()));
        assert!(undone.errors.is_empty(), "{:?}", undone.errors);
        assert_eq!((read(&d.join("f")), read(&a)), ("old".into(), "new".into()));
    }
}

#[test]
fn stopping_drops_everything_queued() {
    let t = dir();
    let w = Worker::start(|| {});
    w.progress.stop_all();
    for n in ["a", "b", "c"] {
        w.submit(Job::NewFile { dir: t.path().into(), name: n.into() });
    }
    assert!((0..3).all(|_| w.done.recv_timeout(std::time::Duration::from_secs(5)).unwrap().cancelled));
    assert!(!w.busy() && names(t.path()).is_empty());
}

#[test]
fn long_names_still_get_a_free_name() {
    let t = dir();
    for name in ["x".repeat(255), format!("{}.txt", "é".repeat(125))] {
        let f = t.path().join(name);
        write(&f, "x");
        let out = go(Job::Copy { items: vec![f], dest: t.path().into(), clash: None });
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        let copy = out.created[0].file_name().unwrap().to_str().expect("no half characters").to_owned();
        assert!(copy.len() <= 255 && copy.contains(" (2)"));
    }
}

#[test]
fn a_failed_copy_with_read_only_folders_is_cleaned_up() {
    let t = dir();
    let (a, d) = (t.path().join("a"), t.path().join("d"));
    write(&a.join("locked/deeper/f"), "x");
    fs::create_dir(&d).unwrap();
    for l in ["locked/deeper", "locked"] {
        fs::set_permissions(a.join(l), fs::Permissions::from_mode(0o555)).unwrap();
    }
    let p = Progress::default();
    let (tmp, _) = stage(&a, &d.join("a"), false, &p).unwrap();
    discard(&tmp, &p);
    assert!(names(&d).is_empty() && p.leftovers.lock().unwrap().is_empty());
    for l in ["locked", "locked/deeper"] {
        fs::set_permissions(a.join(l), fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn a_move_that_loses_a_race_records_nothing() {
    let t = dir();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    write(&a, "mine");
    write(&b, "someone else's");
    let mut steps = vec![];
    assert!(put(&a, &b, true, false, &Progress::default(), &mut steps).is_err());
    assert!(steps.is_empty(), "undo must not touch a file we didn't make");
}

#[test]
fn a_half_finished_move_never_offers_to_remove_the_copy() {
    let Ok(far) = tempfile::tempdir_in("/dev/shm") else { return };
    let t = dir();
    let a = t.path().join("a");
    write(&a.join("free/f"), "1");
    write(&a.join("locked/g"), "2");
    fs::set_permissions(a.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
    let out = go(Job::Move { items: vec![a.clone()], dest: far.path().into(), clash: None });
    fs::set_permissions(a.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(far.path().join("a/locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!((out.errors.len(), out.record.is_none()), (1, true));
    assert_eq!((read(&far.path().join("a/free/f")), read(&far.path().join("a/locked/g"))), ("1".into(), "2".into()));
    assert_eq!(read(&a.join("locked/g")), "2");
}

#[test]
fn undo_gives_up_on_what_is_already_gone() {
    let t = dir();
    let f = t.path().join("f");
    let rec = go(Job::NewFile { dir: t.path().into(), name: "f".into() }).record.unwrap();
    fs::remove_file(&f).unwrap();
    let out = go(Job::Undo(rec));
    assert!(out.undo && out.errors.len() == 1 && out.record.is_none());
}

#[test]
fn replacing_with_two_of_the_same_name_keeps_both() {
    if !trash_sandbox() {
        return;
    }
    let t = dir();
    let (a, b, d) = (t.path().join("a/f"), t.path().join("b/f"), t.path().join("d"));
    write(&a, "1");
    write(&b, "2");
    write(&d.join("f"), "old");
    let out = go(Job::Copy { items: vec![a, b], dest: d.clone(), clash: Some(Clash::Replace) });
    assert_eq!((read(&d.join("f")), read(&d.join("f (2)"))), ("1".into(), "2".into()));
    go(Job::Undo(out.record.unwrap()));
    assert_eq!((names(&d), read(&d.join("f"))), (vec!["f".into()], "old".into()));
}

#[test]
fn renames_many_even_when_names_are_swapped() {
    let t = dir();
    for n in ["a", "b", "c"] {
        write(&t.path().join(n), n);
    }
    write(&t.path().join("d/inside"), "i");
    let p = |n: &str| t.path().join(n);
    let out = go(Job::RenameMany(vec![
        (p("a"), "b".into()),
        (p("b"), "a".into()),
        (p("c"), "x".into()),
        (p("d"), "e".into()),
        (p("d/inside"), "in".into()),
    ]));
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(
        (names(t.path()), read(&p("a")), read(&p("b")), read(&p("e/in"))),
        (vec!["a".into(), "b".into(), "e".into(), "x".into()], "b".into(), "a".into(), "i".into())
    );
    let out = go(Job::Undo(out.record.unwrap()));
    assert!(out.errors.is_empty() && out.record.is_none(), "{:?}", out.errors);
    assert_eq!(
        (names(t.path()), read(&p("a")), read(&p("d/inside"))),
        (vec!["a".into(), "b".into(), "c".into(), "d".into()], "a".into(), "i".into())
    );
}

#[test]
fn renaming_many_does_nothing_if_one_name_is_taken() {
    let t = dir();
    for n in ["a", "b", "taken"] {
        write(&t.path().join(n), n);
    }
    let p = |n: &str| t.path().join(n);
    let out = go(Job::RenameMany(vec![(p("a"), "z".into()), (p("b"), "taken".into())]));
    assert!(out.record.is_none() && !out.errors.is_empty());
    assert_eq!((names(t.path()), read(&p("taken"))), (vec!["a".into(), "b".into(), "taken".into()], "taken".into()));
}

#[test]
fn zips_and_unzips() {
    let t = dir();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    write(&a.join("sub/x.txt"), &"hello ".repeat(100_000));
    write(&a.join("run"), "#!");
    fs::set_permissions(a.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir(a.join("empty")).unwrap();
    symlink("sub", a.join("link")).unwrap();
    fs::create_dir(&b).unwrap();
    let out = go(Job::Compress { items: vec![a.clone()], dest: b.clone(), name: "a.zip".into() });
    assert!(out.errors.is_empty() && out.created == [b.join("a.zip")], "{:?}", out.errors);
    assert!(fs::metadata(b.join("a.zip")).unwrap().len() < 20_000);
    for want in ["a", "a (2)"] {
        let out = go(Job::Extract { archive: b.join("a.zip"), picks: vec![], dest: b.clone() });
        assert!(out.errors.is_empty() && out.created == [b.join(want)], "{:?}", out.errors);
    }
    assert_eq!(read(&b.join("a/sub/x.txt")), "hello ".repeat(100_000));
    assert_eq!(fs::read_link(b.join("a/link")).unwrap(), Path::new("sub"));
    assert!(fs::metadata(b.join("a/run")).unwrap().mode() & 0o100 != 0 && b.join("a/empty").is_dir());
    let time = |p: &Path| fs::metadata(p.join("run")).unwrap().mtime();
    assert!((time(&a) - time(&b.join("a"))).abs() < 2);
    let out = go(Job::Extract { archive: b.join("a.zip"), picks: vec!["a/sub/x.txt".into(), "a/empty".into()], dest: b.clone() });
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(names(&b), ["a", "a (2)", "a.zip", "empty", "x.txt"]);
}

#[test]
fn other_archives_unpack_too() {
    let t = dir();
    write(&t.path().join("one [x] *.txt"), "1");
    write(&t.path().join("d/two"), "2");
    fs::set_permissions(t.path().join("d"), fs::Permissions::from_mode(0o555)).unwrap();
    let made = std::process::Command::new("bsdtar").args(["-czf", "t.tar.gz", "./one [x] *.txt", "./d"]).current_dir(t.path()).status();
    if !made.is_ok_and(|s| s.success()) {
        return eprintln!("skipped: bsdtar isn't installed");
    }
    let tar = t.path().join("t.tar.gz");
    let list = crate::archive::list(&tar, &AtomicBool::new(false)).unwrap();
    assert_eq!(
        list.iter().map(|i| (i.path.to_str().unwrap(), i.is_dir, i.size)).collect::<Vec<_>>(),
        [("one [x] *.txt", false, 1), ("d", true, 0), ("d/two", false, 1)]
    );
    let b = t.path().join("b");
    fs::create_dir(&b).unwrap();
    let out = go(Job::Extract { archive: tar.clone(), picks: vec![], dest: b.clone() });
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!((names(&b), names(&b.join("t"))), (vec!["t".into()], vec!["d".into(), "one [x] *.txt".into()]));
    let out = go(Job::Extract { archive: tar, picks: vec!["one [x] *.txt".into(), "d".into()], dest: b.clone() });
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!(names(&b), ["d", "one [x] *.txt", "t"]);
    for d in ["d", "b/d", "b/t/d"] {
        fs::set_permissions(t.path().join(d), fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn a_hostile_or_damaged_zip_does_no_harm() {
    use std::io::Write;
    let t = dir();
    let b = t.path().join("b");
    fs::create_dir(&b).unwrap();
    let zip = t.path().join("bad.zip");
    let mut z = zip::ZipWriter::new(File::create(&zip).unwrap());
    let how = zip::write::SimpleFileOptions::default();
    z.add_symlink("out", "..", how).unwrap();
    for n in ["../escaped", "out/through", "fine"] {
        z.start_file(n, how).unwrap();
        z.write_all(b"x").unwrap();
    }
    z.finish().unwrap();
    let out = go(Job::Extract { archive: zip.clone(), picks: vec![], dest: b.clone() });
    assert!(!out.errors.is_empty());
    assert_eq!(names(t.path()), ["b", "bad.zip"], "nothing outside the folder");
    assert!(names(&b).iter().all(|n| !n.contains(".part")), "{:?}", names(&b));
    let bytes = fs::read(&zip).unwrap();
    fs::write(&zip, &bytes[..bytes.len() / 2]).unwrap();
    let before = names(&b);
    let out = go(Job::Extract { archive: zip, picks: vec![], dest: b.clone() });
    assert!(out.record.is_none() && !out.errors.is_empty());
    assert_eq!(names(&b), before);
}

#[test]
fn zips_items_that_share_a_name() {
    let t = dir();
    for d in ["a", "b", "c"] {
        write(&t.path().join(d).join("x.txt"), d);
    }
    let items = ["a", "b", "c"].map(|d| t.path().join(d).join("x.txt")).to_vec();
    let out = go(Job::Compress { items, dest: t.path().into(), name: "all.zip".into() });
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let list = crate::archive::list(&t.path().join("all.zip"), &AtomicBool::new(false)).unwrap();
    assert_eq!(list.iter().map(|i| i.path.to_str().unwrap()).collect::<Vec<_>>(), ["x.txt", "x (2).txt", "x (3).txt"]);
}

/// Two names of one file look the same as a drive that ignores case, up to the last step.
#[test]
fn a_second_name_for_the_same_file_is_never_lost() {
    let t = dir();
    let (a, b) = (t.path().join("a"), t.path().join("A"));
    write(&a, "1");
    fs::hard_link(&a, &b).unwrap();
    let out = go(Job::Rename { from: a, name: "A".into() });
    assert!(!out.errors.is_empty() && out.record.is_none());
    assert_eq!(names(t.path()), ["A", "a"]);
}

#[test]
fn the_trash_only_takes_things_in_properly_and_gives_them_back() {
    if !trash_sandbox() {
        return;
    }
    let t = dir();
    let f = t.path().join("put back.txt");
    write(&f, "mine");
    let bin = trash_dir().unwrap();
    fs::create_dir_all(&bin).unwrap();
    let held = |s: &str| names(&bin).into_iter().find(|n| read_opt(&bin.join(n)) == Some(s.into())).map(|n| bin.join(n));
    // Copying in would leave something that can never be put back.
    assert_eq!(go(Job::Copy { items: vec![f.clone()], dest: bin.clone(), clash: None }).errors.len(), 1);
    assert!(go(Job::Move { items: vec![f.clone()], dest: bin.clone(), clash: None }).errors.is_empty());
    let there = held("mine").expect("it's in the Trash");
    assert!(!f.exists());
    assert_eq!(go(Job::Trash(vec![there.clone()])).errors.len(), 1, "once is enough");
    assert_eq!(go(Job::Rename { from: there.clone(), name: "x".into() }).errors.len(), 1);
    // Something took its name meanwhile: that stays.
    write(&f, "newer");
    assert_eq!(go(Job::PutBack(vec![there.clone()])).errors.len(), 1);
    assert_eq!((read(&f), read(&there)), ("newer".into(), "mine".into()));
    fs::remove_file(&f).unwrap();
    let out = go(Job::PutBack(vec![there.clone()]));
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    assert_eq!((read(&f), there.exists(), out.record.is_some()), ("mine".into(), false, true));
}

fn read_opt(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok()
}

#[test]
fn renaming_many_leaves_the_trash_alone() {
    let Some(f) = trash_dir().map(|t| t.join("nothing like this is here")) else { return };
    let out = go(Job::RenameMany(vec![(f, "x".into())]));
    assert_eq!(out.errors, ["That can't be done in the Trash."]);
}
