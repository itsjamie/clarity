//! Run a top-level integration test with null playback sinks. Other tests
//! may already have GStreamer threads reading the process environment.
//! Never change that environment, even once, after libtest starts.

pub fn ran_in_child(name: &str, settings: &[(&str, &str)]) -> bool {
    if std::env::var_os("CLARITY_MEDIA_HEADLESS").is_some()
        && settings
            .iter()
            .all(|(key, value)| std::env::var(key).as_deref() == Ok(*value))
    {
        return false;
    }

    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .env("CLARITY_MEDIA_HEADLESS", "1")
        .envs(settings.iter().copied())
        .args(["--exact", name, "--include-ignored"])
        .args(["--nocapture", "--color=never"])
        .output()
        .expect("start isolated media test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    print!("{stdout}");
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    // libtest exits successfully even when a stale filter matches zero tests.
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "expected one passing child test for {name}, got {}",
        output.status
    );
    true
}
