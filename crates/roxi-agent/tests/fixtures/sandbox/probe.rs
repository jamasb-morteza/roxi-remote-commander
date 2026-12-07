use std::fs;
fn main() {
    assert_eq!(
        fs::read_to_string("/workspace/visible.txt").unwrap(),
        "visible fixture\n"
    );
    assert!(fs::read("/private.txt").is_err());
    assert!(fs::read("/workspace/../private.txt").is_err());
    assert!(fs::write("/workspace/blocked.txt", "no").is_err());
    assert!(fs::write("/blocked.txt", "no").is_err());
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let field = |key: &str| {
        status
            .lines()
            .find(|line| line.starts_with(key))
            .unwrap()
            .split_once(':')
            .unwrap()
            .1
            .trim()
            .to_owned()
    };
    assert_eq!(field("CapEff:"), "0000000000000000");
    assert_eq!(field("NoNewPrivs:"), "1");
    println!(
        "PASS readonly root/workspace, external fixture inaccessible, no effective capabilities, no-new-privileges"
    );
    for (name, expected) in [
        ("cpu.max", "20000 100000"),
        ("memory.max", "67108864"),
        ("memory.swap.max", "0"),
        ("pids.max", "16"),
    ] {
        let actual = fs::read_to_string(format!("/sys/fs/cgroup/{name}")).unwrap();
        assert_eq!(actual.trim(), expected);
        println!("{name}={}", actual.trim());
    }
    println!(
        "io.max={}",
        fs::read_to_string("/sys/fs/cgroup/io.max")
            .map(|v| v.trim().to_owned())
            .unwrap_or_else(|_| "unavailable".into())
    );
}
