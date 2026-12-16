//! Choosing ffmpeg by hand. Own test binary: it changes process-wide state.

use ingestr_lib::tools;

#[test]
fn choose_ffmpeg_checks_and_resets() {
    let d = std::env::temp_dir().join(format!("ingestr-noff-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let fake = d.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    std::fs::write(&fake, b"not a program").unwrap();
    let before = tools::ffmpeg();

    let err = tools::choose_ffmpeg(Some(&fake.to_string_lossy())).unwrap_err();
    assert!(err.contains("isn't a working ffmpeg"), "{err}");
    assert_eq!(tools::ffmpeg(), before, "a bad choice changes nothing");

    if let Some(real) = before.clone() {
        tools::choose_ffmpeg(Some(&real.to_string_lossy())).unwrap();
        assert_eq!(tools::ffmpeg(), Some(real.clone()));
        // ffprobe is taken from the same folder when it's there
        if let Some(fp) = tools::ffprobe() {
            assert_eq!(fp.parent(), real.parent());
        }
    }
    tools::choose_ffmpeg(None).unwrap();
    assert_eq!(tools::ffmpeg(), before);
    let _ = std::fs::remove_dir_all(&d);
}

#[cfg(unix)]
#[test]
fn hung_helpers_are_killed_with_their_children() {
    use std::process::Command;
    use std::time::{Duration, Instant};
    let marker = format!("ingestr-hang-test-{}", std::process::id());
    // Like qlmanage: the program starts a helper of its own and waits on it.
    let mut c = Command::new("/bin/sh");
    c.args(["-c", &format!("sleep 30 & echo {marker}; wait")]);
    let t0 = Instant::now();
    assert!(tools::output_within(&mut c, Duration::from_millis(300)).is_none(), "timed out");
    assert!(t0.elapsed() < Duration::from_secs(3), "gave up in time: {:?}", t0.elapsed());
    std::thread::sleep(Duration::from_millis(200));
    let left = Command::new("pgrep").args(["-f", "sleep 30"]).output().unwrap();
    let mine: Vec<_> = String::from_utf8_lossy(&left.stdout)
        .lines()
        .filter(|pid| {
            // only count sleeps whose parent was our (now killed) shell
            let pp = Command::new("ps").args(["-o", "ppid=", "-p", pid]).output().unwrap();
            String::from_utf8_lossy(&pp.stdout).trim() == "1"
        })
        .map(String::from)
        .collect();
    assert!(mine.is_empty(), "orphaned helper children left running: {mine:?}");

    // A helper that finishes in time returns its output.
    let mut ok = Command::new("/bin/echo");
    ok.arg("hello");
    let o = tools::output_within(&mut ok, Duration::from_secs(5)).unwrap();
    assert!(o.status.success());
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "hello");
}
