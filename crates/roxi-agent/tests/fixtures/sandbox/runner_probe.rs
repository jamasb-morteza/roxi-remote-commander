use std::{fs, time::Duration};
fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == "fail" {
        eprintln!("fixture failure");
        std::process::exit(7)
    }
    if arg == "large" {
        print!("{}", "x".repeat(40000));
        return;
    }
    if arg == "timeout" {
        std::thread::sleep(Duration::from_secs(10));
        return;
    }
    assert_eq!(fs::read_to_string("/workspace/visible.txt").unwrap(), "fixture\n");
    assert!(fs::write("/workspace/no.txt", "no").is_err());
    assert!(fs::read("/private.txt").is_err());
    let route = fs::read_to_string("/proc/net/route").unwrap();
    assert_eq!(route.lines().count(), 1);
    let status = fs::read_to_string("/proc/self/status").unwrap();
    assert!(status.lines().any(|s| s.starts_with("NoNewPrivs:") && s.ends_with('1')));
    assert!(
        status
            .lines()
            .any(|s| s.starts_with("CapEff:") && s.ends_with("0000000000000000"))
    );
    for (name, expected) in [
        ("cpu.max", "25000 100000"),
        ("memory.max", "134217728"),
        ("memory.swap.max", "0"),
        ("pids.max", "16"),
    ] {
        assert_eq!(
            fs::read_to_string(format!("/sys/fs/cgroup/{name}")).unwrap().trim(),
            expected
        );
    }
    println!("PASS actual sandbox runner");
}
