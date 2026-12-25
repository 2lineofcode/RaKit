// Ported from RaKit src-tauri/src/ssh/sftp/tests/protocol_tests.rs at 3cab6227.
use super::*;
#[test]
fn bounded_wire_parser_and_attributes() {
    for bytes in [&[][..], &[0, 0, 0][..], &[255, 255, 255, 255][..]] {
        assert!(Reader(bytes).string().is_err());
    }
    let mut v = vec![];
    put32(&mut v, 13);
    v.extend(123u64.to_be_bytes());
    put32(&mut v, 0o100640);
    put32(&mut v, 1);
    put32(&mut v, 2);
    let e = attrs(&mut Reader(&v)).unwrap();
    assert_eq!(e.kind, "file");
    assert_eq!(e.size, Some(123));
    assert_eq!(e.modified, Some(2));
    assert_eq!(e.mode, "640");
    assert!(attrs(&mut Reader(&[0x40, 0, 0, 0])).is_err());
}
#[test]
fn ssh_subsystem_is_bounded_and_preserves_alias() {
    let h = Host {
        id: 1,
        label: "Test".into(),
        address: "fixture-alias".into(),
        username: "".into(),
        port: None,
        credential_ref: None,
    };
    let cmd = command(&h).unwrap();
    let a: Vec<_> = cmd.get_argv().iter().map(|x| x.to_string_lossy()).collect();
    assert_eq!(&a[a.len() - 3..], ["--", "fixture-alias", "sftp"]);
    for opt in [
        "StrictHostKeyChecking=yes",
        "ClearAllForwardings=yes",
        "BatchMode=yes",
        "ControlPath=none",
        "RemoteCommand=none",
    ] {
        assert!(a.iter().any(|a| a == opt));
    }
}

#[test]
fn pipelined_reads_and_writes_roundtrip_multiple_windows_and_detect_size_changes() {
    let root = std::env::temp_dir().join(format!("rakit-sftp-pipeline-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut client = Client::fixture(&root, cancel.clone()).unwrap();
    let bytes: Vec<_> = (0..600_001).map(|index| (index % 251) as u8).collect();
    let path = root.join("roundtrip").to_string_lossy().into_owned();
    let handle = client.open(&path, true).unwrap();
    let mut offset = 0;
    for chunk in bytes.chunks(8 * 32768) {
        client.write_batch(&handle, offset, chunk).unwrap();
        offset += chunk.len() as u64;
    }
    client.close_handle(&handle).unwrap();
    let handle = client.open(&path, false).unwrap();
    let mut received = vec![];
    while let Some(chunk) = client
        .read_batch(
            &handle,
            received.len() as u64,
            (bytes.len() - received.len()) as u64,
        )
        .unwrap()
    {
        received.extend(chunk);
    }
    assert_eq!(received, bytes);
    assert!(client.read_batch(&handle, bytes.len() as u64, 1).is_err());
    client.close_handle(&handle).unwrap();
    cancel.store(true, Ordering::Release);
    assert!(client.write_batch(b"handle", 0, &[1]).is_err());
    assert!(client.broken);
    drop(client);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn pipeline_accepts_reordered_short_data_and_rejects_duplicate_or_unknown_ids() {
    for mode in ["short", "duplicate", "unknown"] {
        let mut command = Command::new("/usr/bin/python3");
        command
            .arg("-u")
            .arg("-c")
            .arg(
                r#"
import sys, struct
u32=lambda value: struct.pack('>I',value)
def read():
    size=struct.unpack('>I',sys.stdin.buffer.read(4))[0]
    return sys.stdin.buffer.read(size)
def send(data):
    sys.stdout.buffer.write(u32(len(data))+data); sys.stdout.buffer.flush()
read(); send(b'\x02'+u32(3))
requests=[read() for _ in range(8)]
for index,data in reversed(list(enumerate(requests))):
    ident=struct.unpack('>I',data[1:5])[0]
    if sys.argv[1]=='duplicate': ident=struct.unpack('>I',requests[0][1:5])[0]
    if sys.argv[1]=='unknown': ident=99999
    send(b'\x67'+u32(ident)+u32(16384)+bytes([index])*16384)
if sys.argv[1]=='short':
    for index in range(8):
        data=read(); ident=struct.unpack('>I',data[1:5])[0]
        send(b'\x67'+u32(ident)+u32(16384)+bytes([index])*16384)
"#,
            )
            .arg(mode);
        let mut client = Client::spawn(command, None, Arc::new(AtomicBool::new(false))).unwrap();
        let result = client.read_batch(b"handle", 0, 8 * 32768);
        if mode == "short" {
            let bytes = result.unwrap().unwrap();
            assert_eq!(bytes.len(), 8 * 32768);
            for (index, chunk) in bytes.chunks(32768).enumerate() {
                assert!(chunk.iter().all(|byte| *byte == index as u8));
            }
        } else {
            assert!(result.is_err());
            assert!(client.broken);
        }
    }
    for bytes in [&[][..], &[103, 0, 0, 0, 1, 0, 0, 0, 0][..]] {
        assert!(read_data(bytes, 32768).is_err());
    }
}

#[test]
fn pipeline_timeout_applies_per_reply_so_a_slow_but_progressing_batch_completes() {
    let mut command = Command::new("/usr/bin/python3");
    command.arg("-u").arg("-c").arg(
        r#"
import sys, struct, time
u32=lambda value: struct.pack('>I',value)
def read():
    size=struct.unpack('>I',sys.stdin.buffer.read(4))[0]
    return sys.stdin.buffer.read(size)
def send(data):
    sys.stdout.buffer.write(u32(len(data))+data); sys.stdout.buffer.flush()
read(); send(b'\x02'+u32(3))
requests=[read() for _ in range(8)]
for data in requests:
    time.sleep(.2)
    send(b'\x67'+data[1:5]+u32(1)+b'x')
"#,
    );
    let mut client = Client::spawn(command, None, Arc::new(AtomicBool::new(false))).unwrap();
    let replies = client
        .batch(vec![(5, vec![]); 8], Duration::from_secs(1))
        .unwrap();
    assert_eq!(replies.len(), 8);
    assert!(!client.broken);
}
