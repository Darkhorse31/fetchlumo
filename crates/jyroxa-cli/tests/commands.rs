use std::process::Command;

fn run(binary: &str, args: &[&str]) -> String {
    let output = Command::new(binary).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn both_command_names_keep_the_same_interface() {
    let legacy = env!("CARGO_BIN_EXE_jyroxa");
    let current = env!("CARGO_BIN_EXE_fetchlumo");
    let legacy_help = run(legacy, &["--help"]);
    let current_help = run(current, &["--help"]);
    assert!(legacy_help.contains("Usage: jyroxa"));
    assert!(current_help.contains("Usage: fetchlumo"));
    assert_eq!(
        legacy_help.replace("Usage: jyroxa", "Usage: fetchlumo"),
        current_help
    );
    assert_eq!(
        run(legacy, &["--version"]).replace("jyroxa", "fetchlumo"),
        run(current, &["--version"]),
    );
    let args = [
        "grab",
        "Download https://example.invalid/file.zip",
        "--json",
        "--no-probe",
    ];
    assert_eq!(run(legacy, &args), run(current, &args));
}
