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
