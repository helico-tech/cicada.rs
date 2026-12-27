use tempfile::TempDir;

use super::*;
use crate::{LogStream, check_output_store};

fn cursor(text: &str) -> LogCursor {
    text.parse().unwrap()
}

fn line(text: &str) -> LogLine {
    LogLine::new(cicada::time::from_micros(1_764_000_000_000_000), LogStream::Out, text)
}

fn page(texts: &[&str], next: &str) -> LogPage {
    LogPage::new(texts.iter().map(|t| line(t)).collect(), cursor(next))
}

fn store() -> (TempDir, FolderOutputStore) {
    let root = tempfile::tempdir().unwrap();
    let store = FolderOutputStore::new(root.path());
    (root, store)
}

fn days(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}

/// Sets the modification time of the file or (on Unix) folder at `path` to `days` ago.
fn age(path: &Path, days: u64) {
    let file = if path.is_dir() { File::open(path) } else { OpenOptions::new().write(true).open(path) }.unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60)).unwrap();
}

fn modified(path: &Path) -> SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

#[tokio::test]
async fn it_passes_the_check_twice_beside_another_container() {
    let (_root, store) = store();
    store.put_file("other", &CopyFile::new("/kept", "x")).await.unwrap();
    check_output_store(&store).await;
    check_output_store(&store).await;
    assert_eq!(store.files("other").await.unwrap(), [StoredFile::new("/kept", 1, 0o644)]);
}

#[tokio::test]
async fn a_folder_written_in_the_layout_reads_back() {
    let (root, store) = store();
    let folder = root.path().join("containers/factory-run-a-1-e5c22f7387526946");
    assert_eq!(store.folder("factory-run-a-1").unwrap(), folder);
    fs::create_dir_all(folder.join("blobs")).unwrap();
    let logs = concat!(
        r#"{"next":"1764000000:2","lines":[{"time":"2025-11-24T16:00:00Z","stream":"out","text":"one"},"#,
        r#"{"time":"2025-11-24T16:00:00Z","stream":"err","text":"two"}],"extra":1}"#,
        "\n",
        r#"{"next":"1764000001:1","lines":[{"time":"2025-11-24T16:00:01Z","stream":"out","text":"three"}]}"#,
        "\n",
    );
    fs::write(folder.join("logs.ndjson"), logs).unwrap();
    let sha = hex(b"report");
    fs::write(folder.join("blobs").join(&sha), "report").unwrap();
    let index = format!(r#"{{"/out/report.txt":{{"size":6,"mode":420,"sha256":"{sha}","kept":true}}}}"#);
    fs::write(folder.join("files.json"), index).unwrap();

    let name = "factory-run-a-1";
    assert_eq!(store.log_end(name).await.unwrap(), LogEnd::new(Some(cursor("1764000001:1")), 3, 11));
    let read = store.read_logs(name, 1, 10).await.unwrap();
    let texts: Vec<_> = read.iter().map(|s| (s.number, s.line.stream, s.line.text.as_str())).collect();
    assert_eq!(texts, [(1, LogStream::Err, "two"), (2, LogStream::Out, "three")]);
    assert_eq!(store.files(name).await.unwrap(), [StoredFile::new("/out/report.txt", 6, 0o644)]);
    let file = store.read_file(name, "/out/report.txt").await.unwrap().unwrap();
    assert_eq!(
        (file.path.as_str(), file.contents.as_slice(), file.mode),
        ("/out/report.txt", b"report".as_slice(), 0o644)
    );
}

#[test]
fn folder_names_are_safe() {
    let store = FolderOutputStore::new("/srv/outputs");
    for (name, safe) in [
        ("Job", "job-ad617a0fdd57e3f4"),
        ("job", "job-5e8c9902207afaeb"),
        ("factory-run-a-1", "factory-run-a-1-e5c22f7387526946"),
    ] {
        assert_eq!(store.folder(name).unwrap(), Path::new("/srv/outputs/containers").join(safe), "{name}");
        assert!(is_safe_name(safe), "{safe}");
    }
    let long = format!("A{}", "b".repeat(199));
    let safe = stored_name(&long);
    assert_eq!(safe.len(), 64 + 1 + 16);
    assert!(safe.starts_with(&format!("a{}-", "b".repeat(63))), "{safe}");
    assert!(is_safe_name(&safe));
    assert_eq!(store.folder("../x").unwrap_err().kind, OutputErrorKind::Invalid);
    for other in ["notes", "Job-ad617a0fdd57e3f4", "job-ad617a0fdd57e3f", "-ad617a0fdd57e3f4", "job_ad617a0fdd57e3f4"] {
        assert!(!is_safe_name(other), "{other}");
    }
}

#[tokio::test]
async fn names_and_paths_that_differ_in_case_stay_apart() {
    let (_root, store) = store();
    store.put_file("Job", &CopyFile::new("/out/Report", "upper")).await.unwrap();
    store.put_file("job", &CopyFile::new("/out/report", "lower")).await.unwrap();
    store.put_file("job", &CopyFile::new("/out/Report", "upper in job")).await.unwrap();
    assert_eq!(store.files("Job").await.unwrap(), [StoredFile::new("/out/Report", 5, 0o644)]);
    let read = |name, path| {
        let store = store.clone();
        async move { store.read_file(name, path).await.unwrap().unwrap().contents }
    };
    assert_eq!(read("Job", "/out/Report").await, b"upper");
    assert_eq!(read("job", "/out/report").await, b"lower");
    assert_eq!(read("job", "/out/Report").await, b"upper in job");
}

#[tokio::test]
async fn a_cut_off_append_is_not_read_and_the_next_drops_it() {
    let (_root, store) = store();
    store.append_logs("c", None, &page(&["a", "b"], "1:2")).await.unwrap();
    let log = store.folder("c").unwrap().join("logs.ndjson");
    let mut file = OpenOptions::new().append(true).open(&log).unwrap();
    file.write_all(br#"{"next":"2:1","lines":[{"time":"#).unwrap();
    drop(file);
    assert_eq!(store.log_end("c").await.unwrap(), LogEnd::new(Some(cursor("1:2")), 2, 2));
    assert_eq!(store.read_logs("c", 0, 10).await.unwrap().len(), 2);

    assert_eq!(store.append_logs("c", Some(&cursor("1:2")), &page(&["c"], "2:1")).await.unwrap(), 3);
    let text = fs::read_to_string(&log).unwrap();
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.ends_with('\n'));
    let texts: Vec<_> = store.read_logs("c", 0, 10).await.unwrap().into_iter().map(|s| s.line.text).collect();
    assert_eq!(texts, ["a", "b", "c"]);
}

/// Everything before the last record is overwritten: an append, and `log_end`, still know where the log ends.
#[tokio::test]
async fn an_append_needs_only_the_last_record_of_a_long_log() {
    let (_root, store) = store();
    let mut after = None;
    for i in 0..200 {
        let next = cursor(&format!("{}:1", i + 1));
        store.append_logs("c", after.as_ref(), &page(&["0123456789"; 10], &next.to_string())).await.unwrap();
        after = Some(next);
    }
    let log = store.folder("c").unwrap().join("logs.ndjson");
    let mut bytes = fs::read(&log).unwrap();
    let last = bytes[..bytes.len() - 1].iter().rposition(|byte| *byte == b'\n').unwrap();
    bytes[..last].fill(b'x');
    fs::write(&log, &bytes).unwrap();

    let end = store.log_end("c").await.unwrap();
    assert_eq!((end.cursor, end.lines), (after, 2000));
    assert_eq!(store.append_logs("c", after.as_ref(), &page(&["more"], "999:1")).await.unwrap(), 2001);
    let end = store.log_end("c").await.unwrap();
    assert_eq!((end.cursor, end.lines), (Some(cursor("999:1")), 2001));
}

/// A file that counts the bytes read from it.
struct Counting(File, u64);

impl Read for Counting {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.0.read(buffer)?;
        self.1 += read as u64;
        Ok(read)
    }
}

impl Seek for Counting {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

#[tokio::test]
async fn the_end_of_a_long_log_is_read_from_a_bounded_part_of_it() {
    let (_root, store) = store();
    let text = "x".repeat(1000);
    let mut after = None;
    // Records of 100 bytes and of 100 kB, which takes more than the first step.
    for (count, lines) in [(1, 1), (100, 100), (101, 1)] {
        while after.is_none_or(|(i, _)| i < count) {
            let i = after.map_or(0, |(i, _)| i) + 1;
            let next = cursor(&format!("{i}:1"));
            let page = page(&vec![text.as_str(); lines], &next.to_string());
            store.append_logs("c", after.map(|(_, cursor)| cursor).as_ref(), &page).await.unwrap();
            after = Some((i, next));
        }
        let file = File::open(store.folder("c").unwrap().join("logs.ndjson")).unwrap();
        let length = file.metadata().unwrap().len();
        let mut file = Counting(file, 0);
        let tail = last_record(&mut file).unwrap().unwrap();
        assert_eq!(tail.end, store.log_end("c").await.unwrap());
        assert_eq!((tail.end.cursor, tail.length), (after.map(|(_, cursor)| cursor), length));
        assert!(file.1 <= 64 * 1024 * (1 + 2 + 4), "read {} of {length} bytes", file.1);
    }
    let end = store.log_end("c").await.unwrap();
    assert_eq!((end.lines, end.bytes), (1 + 99 * 100 + 1, 1000 * (1 + 99 * 100 + 1)));
}

/// The record of an append of `page` that brings the log to `stored`, as the store writes it.
fn record(page: &LogPage, stored: Stored) -> Vec<u8> {
    let record = RecordOut { next: &page.next, stored, cut: page.cut, lines: &page.lines };
    [serde_json::to_vec(&record).unwrap(), b"\n".to_vec()].concat()
}

/// A page from anywhere in a long log is the same as one of a reader that counts from the start, and reads only the
/// records it needs and a few steps to find them.
#[test]
fn a_page_of_a_long_log_is_read_from_a_bounded_part_of_it() {
    let (root, _) = store();
    let (mut texts, mut log) = (Vec::<String>::new(), Vec::new());
    // Pages of one short line, of none, of 500 lines, and of one line that is longer than the steps of the search.
    for i in 1..=3000 {
        let page_texts: Vec<String> = match i % 50 {
            7 => (0..500).map(|n| format!("{i}-{n} {}", "x".repeat(200))).collect(),
            11 => Vec::new(),
            13 => vec![format!("{i} {}", "y".repeat(200_000))],
            _ => vec![i.to_string()],
        };
        let lines: Vec<&str> = page_texts.iter().map(String::as_str).collect();
        let page = page(&lines, &format!("{i}:1"));
        texts.extend(page_texts);
        log.extend(record(&page, Stored { lines: texts.len() as u64, bytes: 0 }));
    }
    let path = root.path().join("log");
    fs::write(&path, &log).unwrap();
    let mut file = Counting(File::open(path).unwrap(), 0);
    let last = texts.len() as u64;
    for from in (0..last).step_by(997).chain([1, 499, 500, 501, last - 1, last, last + 1, u64::MAX]) {
        file.1 = 0;
        let read = read_lines(&mut file, from, 3).unwrap();
        let read: Vec<_> = read.iter().map(|stored| (stored.number, stored.line.text.as_str())).collect();
        let all = texts.iter().enumerate().map(|(number, text)| (number as u64, text.as_str()));
        assert_eq!(read, all.skip(usize::try_from(from).unwrap_or(usize::MAX)).take(3).collect::<Vec<_>>(), "{from}");
        assert!(file.1 <= 1_500_000, "from {from}: read {} of {} bytes", file.1, log.len());
    }
}

/// The same page comes from a log whose first records do not say what is stored, and that ends in a cut-off record.
#[tokio::test]
async fn a_page_of_a_mixed_log_has_the_right_lines() {
    let (_root, store) = store();
    let log = store.folder("c").unwrap().join("logs.ndjson");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    let text = "x".repeat(1000);
    let old = |i: u64| {
        let line = serde_json::to_value(line(&format!("{i} {text}"))).unwrap();
        format!("{}\n", serde_json::json!({"next": format!("{i}:1"), "lines": [line]})).into_bytes()
    };
    let new = |i: u64| {
        record(&page(&[&format!("{i} {text}")], &format!("{i}:1")), Stored { lines: i + 1, bytes: (i + 1) * 1000 })
    };
    let whole: Vec<u8> = (0..200).flat_map(old).chain((200..400).flat_map(new)).collect();
    let last = whole[..whole.len() - 1].iter().rposition(|byte| *byte == b'\n').unwrap() + 1;
    for cut in [whole.len(), whole.len() - 1, last + 100, last + 10, last] {
        fs::write(&log, &whole[..cut]).unwrap();
        let count = if cut == whole.len() { 400 } else { 399 };
        for from in (0..=401).step_by(3).chain([199, 200, 201, 398, 399, 400]) {
            let read = store.read_logs("c", from, 2).await.unwrap();
            let numbers: Vec<u64> = read.iter().map(|stored| stored.number).collect();
            assert_eq!(numbers, (from..count.max(from)).take(2).collect::<Vec<_>>(), "from {from}, cut at {cut}");
            assert!(read.iter().all(|s| s.line.text.starts_with(&format!("{} ", s.number))), "from {from}");
        }
    }
}

/// Readers of one container do not wait for each other; a writer waits for them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_goes_on_beside_another_read() {
    let (_root, store) = store();
    store.append_logs("c", None, &page(&["a"], "1:1")).await.unwrap();
    let folder = store.folder("c").unwrap();
    let (held, is_held) = std::sync::mpsc::channel();
    let (go, let_go) = std::sync::mpsc::channel::<()>();
    let reader = std::thread::spawn(move || {
        let _guard = lock(&folder).read().unwrap();
        held.send(()).unwrap();
        let _ = let_go.recv();
    });
    is_held.recv().unwrap();
    let wait = Duration::from_secs(30);
    assert_eq!(tokio::time::timeout(wait, store.read_logs("c", 0, 10)).await.unwrap().unwrap().len(), 1);
    assert_eq!(tokio::time::timeout(wait, store.log_end("c")).await.unwrap().unwrap().lines, 1);
    let (after, more) = (cursor("1:1"), page(&["b"], "2:1"));
    let append = store.append_logs("c", Some(&after), &more);
    tokio::pin!(append);
    assert!(tokio::time::timeout(Duration::from_millis(100), &mut append).await.is_err(), "the append waits");
    go.send(()).unwrap();
    assert_eq!(append.await.unwrap(), 2);
    reader.join().unwrap();
}

/// A log of an earlier version, whose records do not say what is stored, is counted once and goes on; `cut` is kept.
#[tokio::test]
async fn a_log_without_counts_goes_on_with_them() {
    let (_root, store) = store();
    let folder = store.folder("c").unwrap();
    fs::create_dir_all(&folder).unwrap();
    let old = r#"{"next":"1:1","lines":[{"time":"2025-11-24T16:00:00Z","stream":"out","text":"one"}]}"#;
    fs::write(folder.join("logs.ndjson"), format!("{old}\n")).unwrap();
    let mut second = page(&["two!"], "2:1");
    second.cut = true;
    assert_eq!(store.append_logs("c", Some(&cursor("1:1")), &second).await.unwrap(), 2);
    let text = fs::read_to_string(folder.join("logs.ndjson")).unwrap();
    let last: serde_json::Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!((&last["stored"], &last["cut"]), (&serde_json::json!({"lines": 2, "bytes": 7}), &true.into()));
    assert!(store.log_end("c").await.unwrap().cut);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_values_on_one_root_guard_parallel_appends() {
    let root = tempfile::tempdir().unwrap();
    for round in 0..20 {
        let name = format!("c{round}");
        let stores = [FolderOutputStore::new(root.path()), FolderOutputStore::new(root.path())];
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let tasks = stores.map(|store| {
            let (name, barrier) = (name.clone(), barrier.clone());
            tokio::spawn(async move {
                barrier.wait().await;
                store.append_logs(&name, None, &page(&["x"], "1:1")).await
            })
        });
        let mut results = Vec::new();
        for task in tasks {
            results.push(task.await.unwrap());
        }
        let stored = results.iter().filter(|r| r.is_ok()).count();
        let conflicts = results.iter().filter(|r| r.as_ref().is_err_and(|e| e.kind == OutputErrorKind::Conflict));
        assert_eq!((stored, conflicts.count()), (1, 1), "{results:?}");
        assert_eq!(FolderOutputStore::new(root.path()).log_end(&name).await.unwrap().lines, 1);
    }
}

#[tokio::test]
async fn an_equal_put_writes_nothing_and_a_replaced_file_reads_new_contents() {
    let (_root, store) = store();
    let mut file = CopyFile::new("/out/a", "one");
    file.mode = 0o600;
    store.put_file("c", &file).await.unwrap();
    let folder = store.folder("c").unwrap();
    let index = folder.join("files.json");
    age(&index, 2);
    let before = modified(&index);
    store.put_file("c", &file).await.unwrap();
    assert_eq!(modified(&index), before, "an equal put leaves files.json untouched");

    store.put_file("c", &CopyFile::new("//out/./a", "two")).await.unwrap();
    let read = store.read_file("c", "/out/a").await.unwrap().unwrap();
    assert_eq!((read.contents.as_slice(), read.mode), (b"two".as_slice(), 0o644));
    assert!(folder.join("blobs").join(hex(b"one")).exists(), "a replaced file's old blob stays");
    assert_eq!(fs::read_dir(folder.join("tmp")).unwrap().count(), 0, "tmp/ ends empty");
}

#[tokio::test]
async fn a_damaged_index_is_other_without_a_host_path() {
    let (root, store) = store();
    let root_text = root.path().to_str().unwrap();
    store.put_file("c", &CopyFile::new("/out/a", "x")).await.unwrap();
    let index = store.folder("c").unwrap().join("files.json");

    fs::write(&index, r#"{"/out/a":{"size":1,"mode":420,"sha256":"../x"}}"#).unwrap();
    let error = store.read_file("c", "/out/a").await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Other);
    assert!(error.message.contains("\"../x\"") && !error.message.contains(root_text), "{error}");

    fs::write(&index, "not json").unwrap();
    for error in [store.files("c").await.unwrap_err(), store.read_file("c", "/out/a").await.unwrap_err()] {
        assert_eq!(error.kind, OutputErrorKind::Other);
        assert!(error.message.starts_with("outputs of c are damaged") && !error.message.contains(root_text), "{error}");
    }

    let missing = format!(r#"{{"/out/a":{{"size":1,"mode":420,"sha256":"{}"}}}}"#, hex(b"gone"));
    fs::write(&index, missing).unwrap();
    let error = store.read_file("c", "/out/a").await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Other);
    assert!(!error.message.contains(root_text), "{error}");
}

#[tokio::test]
async fn a_missing_root_reads_as_empty_and_the_first_write_makes_it() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("missing/root");
    let store = FolderOutputStore::new(&root).with_retention_days(days(1));
    assert_eq!(store.log_end("c").await.unwrap(), LogEnd::default());
    assert!(store.read_logs("c", 0, 10).await.unwrap().is_empty());
    assert!(store.files("c").await.unwrap().is_empty());
    assert_eq!(store.read_file("c", "/a").await.unwrap(), None);
    store.remove("c").await.unwrap();
    assert_eq!(store.expire().await.unwrap(), 0);
    assert!(!root.exists(), "reads make nothing");

    assert_eq!(
        store.append_logs("c", Some(&cursor("1:1")), &page(&["x"], "2:1")).await.unwrap_err().kind,
        OutputErrorKind::Conflict
    );
    assert!(!root.exists(), "a refused append makes nothing");
    assert_eq!(store.append_logs("c", None, &page(&["x"], "1:1")).await.unwrap(), 1);
    assert_eq!(store.log_end("c").await.unwrap(), LogEnd::new(Some(cursor("1:1")), 1, 1));
    assert!(store.folder("c").unwrap().join("logs.ndjson").is_file());
}

#[tokio::test]
async fn expire_removes_folders_past_the_retention() {
    let (root, plain) = store();
    let store = plain.clone().with_retention_days(days(30));
    assert_eq!(store.expire().await.unwrap(), 0, "a missing containers/ gives 0");
    for name in ["old", "fresh"] {
        store.append_logs(name, None, &page(&["x"], "1:1")).await.unwrap();
        store.put_file(name, &CopyFile::new("/a", "x")).await.unwrap();
    }
    for (name, days) in [("old", 31), ("fresh", 29)] {
        let folder = store.folder(name).unwrap();
        age(&folder.join("logs.ndjson"), days);
        age(&folder.join("files.json"), days);
    }
    assert_eq!(plain.expire().await.unwrap(), 0, "no retention removes nothing");
    let spared = stored_name("old");
    assert_eq!(store.expire_except(move |name| name == spared).await.unwrap(), 0, "a container that is spared stays");
    assert!(store.folder("old").unwrap().exists());

    assert_eq!(store.expire().await.unwrap(), 1);
    assert!(!store.folder("old").unwrap().exists());
    assert_eq!(store.files("fresh").await.unwrap().len(), 1);
    assert_eq!(fs::read_dir(root.path().join("containers")).unwrap().count(), 1);
}

/// A runtime waits for its blocking threads, so a node that stops would wait for the whole removal.
#[test]
fn a_dropped_expire_stops_after_the_container_it_is_at() {
    let (root, store) = store();
    let store = store.with_retention_days(days(1));
    let containers = root.path().join("containers");
    for i in 0..5 {
        let folder = store.folder(&format!("old-{i}")).unwrap();
        fs::create_dir_all(&folder).unwrap();
        age(&folder, 2);
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    // The removal waits for the lock of its first folder, so it cannot be done before the future is dropped.
    let locks: Vec<_> = LOCKS.iter().map(|lock| lock.write().unwrap_or_else(PoisonError::into_inner)).collect();
    let expired = runtime.block_on(async { tokio::time::timeout(Duration::from_millis(50), store.expire()).await });
    assert!(expired.is_err());
    drop(locks);
    drop(runtime);
    assert!(fs::read_dir(containers).unwrap().count() >= 4);
}

#[cfg(unix)]
#[tokio::test]
async fn expire_leaves_unknown_entries_and_counts_a_bare_folder_by_its_own_time() {
    let (root, store) = store();
    let store = store.with_retention_days(days(30));
    let containers = root.path().join("containers");
    let outside = root.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(containers.join("notes")).unwrap();
    fs::write(containers.join("stray-0123456789abcdef"), "x").unwrap();
    std::os::unix::fs::symlink(&outside, containers.join("link-0123456789abcdef")).unwrap();
    age(&containers.join("stray-0123456789abcdef"), 40);
    age(&containers.join("notes"), 40);
    age(&outside, 40);

    for (name, days) in [("bare-old", 31), ("bare-fresh", 29)] {
        let folder = store.folder(name).unwrap();
        fs::create_dir_all(folder.join("tmp")).unwrap();
        age(&folder, days);
    }
    assert_eq!(store.expire().await.unwrap(), 1);
    assert!(!store.folder("bare-old").unwrap().exists());
    assert!(store.folder("bare-fresh").unwrap().exists());
    for kept in ["notes", "stray-0123456789abcdef", "link-0123456789abcdef"] {
        assert!(containers.join(kept).symlink_metadata().is_ok(), "{kept} stays");
    }
    assert!(outside.is_dir());
}
