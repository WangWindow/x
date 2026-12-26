use super::*;
use crate::{AtomicFile, CancellationToken};
use std::io::{Read, SeekFrom, Write};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("x-parts-{name}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn reads_across_unequal_parts_and_reports_a_gap() {
    let dir = temp_dir("read");
    let first = dir.join("a.7z.001");
    let second = dir.join("a.7z.002");
    let third = dir.join("a.7z.003");
    fs::write(&first, b"one").unwrap();
    fs::write(&third, b"three").unwrap();
    assert!(
        matches!(open(&first),Err(ArchiveError::VolumeNotFound(name)) if name.ends_with("a.7z.002"))
    );
    fs::write(&second, b"2").unwrap();
    let mut reader = open(&first).unwrap();
    assert!(reader.seek(SeekFrom::Current(-1)).is_err());
    reader.seek(SeekFrom::End(-7)).unwrap();
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes, b"e2th");
    reader.rewind().unwrap();
    let mut all = Vec::new();
    reader.read_to_end(&mut all).unwrap();
    assert_eq!(&all, b"one2three");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn existing_or_cancelled_set_does_not_publish_any_part() {
    let dir = temp_dir("write");
    let base = dir.join("setup.7z");
    let existing = dir.join("setup.7z.005");
    let stream = || {
        let mut output = AtomicFile::create(&base).unwrap();
        output.write_all(b"data").unwrap();
        output
    };
    fs::write(&existing, b"keep").unwrap();
    let token = CancellationToken::new();
    assert!(publish(stream(), &base, 2, &token).is_err());
    assert_eq!(fs::read(&existing).unwrap(), b"keep");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_file(existing).unwrap();
    token.cancel();
    assert!(matches!(
        publish(stream(), &base, 2, &token),
        Err(ArchiveError::Cancelled)
    ));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    publish(stream(), &base, 2, &CancellationToken::new()).unwrap();
    assert_eq!(fs::read(first_volume_path(&base)).unwrap(), b"da");
    assert_eq!(fs::read(dir.join("setup.7z.002")).unwrap(), b"ta");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn zip_end_record_can_span_parts_but_must_be_complete() {
    let dir = temp_dir("zip-end");
    let first = dir.join("empty.zip.001");
    let last = dir.join("empty.zip.002");
    fs::write(&first, b"PK\x05\x06").unwrap();
    assert!(matches!(open(&first), Err(ArchiveError::DataError(_))));
    fs::write(&last, [0; 18]).unwrap();
    let mut input = open(&first).unwrap();
    assert_eq!(input.stream_position().unwrap(), 0);
    fs::remove_dir_all(dir).unwrap();
}
