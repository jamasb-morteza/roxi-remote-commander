//! Terminal UI primitives for the interactive `roxicommander` CLI.
//! Zero external TUI crates: pure ANSI + rounded Unicode boxes + raw-mode arrow navigation.
#[cfg(unix)]
use std::os::unix::io::AsRawFd;
use std::{
    io::{self, BufRead, IsTerminal, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub fn color_enabled() -> bool {
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    is_stdout_tty()
}

pub fn is_stdin_tty() -> bool {
    io::stdin().is_terminal()
}

pub fn is_stdout_tty() -> bool {
    io::stdout().is_terminal()
}

pub fn style(code: &str, text: &str) -> String {
    if color_enabled() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn bold(text: &str) -> String {
    style("1", text)
}
pub fn dim(text: &str) -> String {
    style("2", text)
}
pub fn cyan(text: &str) -> String {
    style("36", text)
}
pub fn bold_cyan(text: &str) -> String {
    style("1;36", text)
}
pub fn green(text: &str) -> String {
    style("32", text)
}
pub fn bold_green(text: &str) -> String {
    style("1;32", text)
}
pub fn yellow(text: &str) -> String {
    style("33", text)
}
pub fn bold_yellow(text: &str) -> String {
    style("1;33", text)
}
pub fn red(text: &str) -> String {
    style("31", text)
}
pub fn bold_red(text: &str) -> String {
    style("1;31", text)
}
pub fn magenta(text: &str) -> String {
    style("1;35", text)
}

pub fn pill_green(text: &str) -> String {
    if color_enabled() {
        format!("\x1b[1;30;42m {text} \x1b[0m")
    } else {
        format!("[{text}]")
    }
}

pub fn pill_cyan(text: &str) -> String {
    if color_enabled() {
        format!("\x1b[1;30;46m {text} \x1b[0m")
    } else {
        format!("[{text}]")
    }
}

pub fn pill_yellow(text: &str) -> String {
    if color_enabled() {
        format!("\x1b[1;30;43m {text} \x1b[0m")
    } else {
        format!("[{text}]")
    }
}

pub fn pill_dim(text: &str) -> String {
    if color_enabled() {
        format!("\x1b[37;100m {text} \x1b[0m")
    } else {
        format!("[{text}]")
    }
}

/// Compute visible display column count, skipping ANSI CSI escape sequences.
pub fn visible_len(s: &str) -> usize {
    let mut len = 0usize;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for n in chars.by_ref() {
                if ('@'..='~').contains(&n) {
                    break;
                }
            }
        } else {
            len += 1;
        }
    }
    len
}

fn term_width() -> usize {
    #[cfg(unix)]
    {
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::ioctl(io::stdout().as_raw_fd(), libc::TIOCGWINSZ, &mut ws) };
        if rc == 0 && ws.ws_col >= 48 {
            return (ws.ws_col as usize).min(96);
        }
    }
    72
}

pub fn banner(subtitle: &str) {
    let width = term_width().min(66);
    let inner = width.saturating_sub(2);
    let top = format!("╭{}╮", "─".repeat(inner));
    let bot = format!("╰{}╯", "─".repeat(inner));

    let title_plain = format!(" ▸ Roxi Commander  v{}", env!("CARGO_PKG_VERSION"));
    let title_styled = format!(
        " {} {}  {}",
        bold_cyan("▸"),
        bold("Roxi Commander"),
        dim(&format!("v{}", env!("CARGO_PKG_VERSION")))
    );
    let title_pad = inner.saturating_sub(visible_len(&title_plain));

    let sub_line = format!("   {}", dim(subtitle));
    let sub_pad = inner.saturating_sub(visible_len(&sub_line));

    println!();
    println!("{}", cyan(&top));
    println!("{}{}{}{}", cyan("│"), title_styled, " ".repeat(title_pad), cyan("│"));
    if !subtitle.is_empty() {
        println!("{}{}{}{}", cyan("│"), sub_line, " ".repeat(sub_pad), cyan("│"));
    }
    println!("{}", cyan(&bot));
}

pub fn card(title: &str, lines: &[String]) {
    let max_content = lines
        .iter()
        .map(|l| visible_len(l))
        .max()
        .unwrap_or(0)
        .max(visible_len(title) + 4);
    let width = (max_content + 4).clamp(44, term_width());
    let inner = width.saturating_sub(2);

    let title_str = format!(" {title} ");
    let title_vis = visible_len(&title_str);
    let right_bar = inner.saturating_sub(title_vis + 1);
    println!(
        "{}{}{}{}",
        dim("╭─"),
        bold(&title_str),
        dim(&"─".repeat(right_bar)),
        dim("╮")
    );
    for line in lines {
        let vis = visible_len(line);
        if vis + 2 <= inner {
            let pad = inner - 2 - vis;
            println!("{} {}{} {}", dim("│"), line, " ".repeat(pad), dim("│"));
        } else {
            println!("{} {}", dim("│"), line);
        }
    }
    println!("{}", dim(&format!("╰{}╯", "─".repeat(inner))));
}

pub fn step(n: usize, total: usize, title: &str) {
    println!("\n{} {}", magenta(&format!("Step {n}/{total}")), bold(title));
}

pub fn ok(msg: &str) {
    println!("  {} {}", bold_green("✓"), msg);
}

pub fn warn(msg: &str) {
    println!("  {} {}", bold_yellow("!"), msg);
}

pub fn err(msg: &str) {
    eprintln!("  {} {}", bold_red("✕"), msg);
}

pub fn info(msg: &str) {
    println!("  {} {}", cyan("•"), msg);
}

pub fn prompt_text(label: &str, default: &str) -> io::Result<String> {
    if default.is_empty() {
        print!("  {} {}: ", bold_cyan("›"), bold(label));
    } else {
        print!(
            "  {} {} {}: ",
            bold_cyan("›"),
            bold(label),
            dim(&format!("[{default}]"))
        );
    }
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    let trimmed = line.trim();
    if trimmed.is_empty() {
        Ok(default.to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

pub fn prompt_confirm(label: &str, default_yes: bool) -> io::Result<bool> {
    let hint = if default_yes { "Y/n" } else { "y/N" };
    print!("  {} {} {}: ", bold_cyan("?"), bold(label), dim(&format!("[{hint}]")));
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    let v = line.trim().to_ascii_lowercase();
    if v.is_empty() {
        Ok(default_yes)
    } else {
        Ok(matches!(v.as_str(), "y" | "yes"))
    }
}

#[cfg(unix)]
struct RawTermGuard {
    fd: i32,
    original: libc::termios,
}

#[cfg(unix)]
impl RawTermGuard {
    fn enable() -> Option<Self> {
        let fd = io::stdin().as_raw_fd();
        let mut original: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut original) } != 0 {
            return None;
        }
        let mut raw = original;
        raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG);
        raw.c_cc[libc::VMIN] = 1;
        raw.c_cc[libc::VTIME] = 0;
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
            return None;
        }
        Some(Self { fd, original })
    }
}

#[cfg(unix)]
impl Drop for RawTermGuard {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.original);
        }
    }
}

#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
enum KeyAction {
    Up,
    Down,
    First,
    Last,
    Confirm,
    QuickPick(usize),
    Cancel,
    Ignore,
}

#[cfg(unix)]
fn read_raw_byte(fd: i32) -> io::Result<Option<u8>> {
    let mut byte = 0u8;
    loop {
        let n = unsafe { libc::read(fd, (&mut byte as *mut u8).cast(), 1) };
        if n == 1 {
            return Ok(Some(byte));
        }
        if n == 0 {
            return Ok(None);
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

#[cfg(unix)]
fn read_raw_byte_timeout(fd: i32, timeout_ms: i32) -> io::Result<Option<u8>> {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let ready = loop {
        let r = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if r < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        break r;
    };
    if ready <= 0 {
        return Ok(None);
    }
    read_raw_byte(fd)
}

#[cfg(unix)]
fn read_key_action(fd: i32) -> io::Result<KeyAction> {
    let Some(first) = read_raw_byte(fd)? else {
        return Ok(KeyAction::Cancel);
    };
    match first {
        b'\r' | b'\n' | b' ' => Ok(KeyAction::Confirm),
        b'q' | b'Q' | 3 | 4 => Ok(KeyAction::Cancel),
        b'k' | b'K' | b'w' | b'W' => Ok(KeyAction::Up),
        b'j' | b'J' | b's' | b'S' | b'\t' => Ok(KeyAction::Down),
        b'1'..=b'9' => Ok(KeyAction::QuickPick((first - b'1') as usize)),
        0x1b => {
            // Read directly from kernel fd (bypassing std::io::Stdin's BufReader) so multi-byte
            // arrow-key sequences are never swallowed before poll().
            let Some(next) = read_raw_byte_timeout(fd, 50)? else {
                return Ok(KeyAction::Cancel);
            };
            match next {
                b'[' => {
                    let mut params = [0u8; 16];
                    let mut plen = 0usize;
                    for _ in 0..16 {
                        let Some(b) = read_raw_byte_timeout(fd, 25)? else {
                            return Ok(KeyAction::Ignore);
                        };
                        if (0x40..=0x7e).contains(&b) {
                            return Ok(match b {
                                b'A' | b'Z' => KeyAction::Up,
                                b'B' => KeyAction::Down,
                                b'H' => KeyAction::First,
                                b'F' => KeyAction::Last,
                                b'~' => match params.first().copied() {
                                    Some(b'1' | b'7') => KeyAction::First,
                                    Some(b'4' | b'8') => KeyAction::Last,
                                    Some(b'5') => KeyAction::Up,
                                    Some(b'6') => KeyAction::Down,
                                    _ => KeyAction::Ignore,
                                },
                                _ => KeyAction::Ignore,
                            });
                        }
                        if plen < params.len() {
                            params[plen] = b;
                            plen += 1;
                        }
                    }
                    Ok(KeyAction::Ignore)
                }
                b'O' => match read_raw_byte_timeout(fd, 25)? {
                    Some(b'A') => Ok(KeyAction::Up),
                    Some(b'B') => Ok(KeyAction::Down),
                    Some(b'H') => Ok(KeyAction::First),
                    Some(b'F') => Ok(KeyAction::Last),
                    _ => Ok(KeyAction::Ignore),
                },
                _ => Ok(KeyAction::Ignore),
            }
        }
        _ => Ok(KeyAction::Ignore),
    }
}

/// Interactive arrow-key selector (`↑`/`↓` + `Enter`, `j`/`k`, `1..9`, `Esc`/`q` to cancel).
/// Falls back cleanly to a numbered prompt when stdin/stdout is not a TTY.
pub fn select(title: &str, items: &[(&str, &str)], default_idx: usize) -> io::Result<Option<usize>> {
    if items.is_empty() {
        return Ok(None);
    }
    let default_idx = default_idx.min(items.len() - 1);

    #[cfg(unix)]
    let raw_mode_supported = is_stdin_tty() && is_stdout_tty();
    #[cfg(not(unix))]
    let raw_mode_supported = false;

    if !raw_mode_supported {
        println!("  {}", bold(title));
        for (i, (label, desc)) in items.iter().enumerate() {
            let mark = if i == default_idx { "*" } else { " " };
            if desc.is_empty() {
                println!("   {mark} [{}] {}", i + 1, label);
            } else {
                println!("   {mark} [{}] {} — {}", i + 1, label, desc);
            }
        }
        let ans = prompt_text("Choose number", &(default_idx + 1).to_string())?;
        let idx = ans.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        return Ok(idx.filter(|i| *i < items.len()).or(Some(default_idx)));
    }

    #[cfg(not(unix))]
    {
        Ok(Some(default_idx))
    }

    #[cfg(unix)]
    {
        let mut selected = default_idx;
        let Some(_guard) = RawTermGuard::enable() else {
            return Ok(Some(default_idx));
        };

        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[?25l");
        println!(
            "  {} {}",
            bold(title),
            dim("(↑/↓ to move, Enter to select, Esc/q to cancel)")
        );

        let render = |out: &mut io::Stdout, sel: usize, first: bool| -> io::Result<()> {
            if !first {
                write!(out, "\x1b[{}A", items.len())?;
            }
            for (i, (label, desc)) in items.iter().enumerate() {
                write!(out, "\r\x1b[2K")?;
                if i == sel {
                    if desc.is_empty() {
                        writeln!(out, "   {} {}", bold_cyan("❯"), bold_cyan(label))?;
                    } else {
                        writeln!(out, "   {} {}  {}", bold_cyan("❯"), bold_cyan(label), dim(desc))?;
                    }
                } else if desc.is_empty() {
                    writeln!(out, "     {}", label)?;
                } else {
                    writeln!(out, "     {}  {}", label, dim(desc))?;
                }
            }
            out.flush()
        };

        render(&mut stdout, selected, true)?;

        let stdin_fd = io::stdin().as_raw_fd();
        let result = loop {
            match read_key_action(stdin_fd)? {
                KeyAction::Confirm => break Some(selected),
                KeyAction::Cancel => break None,
                KeyAction::Up => {
                    selected = if selected == 0 { items.len() - 1 } else { selected - 1 };
                    render(&mut stdout, selected, false)?;
                }
                KeyAction::Down => {
                    selected = (selected + 1) % items.len();
                    render(&mut stdout, selected, false)?;
                }
                KeyAction::First => {
                    selected = 0;
                    render(&mut stdout, selected, false)?;
                }
                KeyAction::Last => {
                    selected = items.len() - 1;
                    render(&mut stdout, selected, false)?;
                }
                KeyAction::QuickPick(idx) => {
                    if idx < items.len() {
                        selected = idx;
                        render(&mut stdout, selected, false)?;
                        break Some(selected);
                    }
                }
                KeyAction::Ignore => {}
            }
        };

        let _ = write!(stdout, "\x1b[?25h");
        let _ = stdout.flush();
        Ok(result)
    }
}

pub struct Spinner {
    done: Arc<AtomicBool>,
    handle: Option<tokio::task::JoinHandle<()>>,
}

impl Spinner {
    pub fn start(message: impl Into<String>) -> Self {
        let msg = message.into();
        let done = Arc::new(AtomicBool::new(false));
        if !is_stdout_tty() {
            println!("  … {msg}");
            return Self { done, handle: None };
        }
        let flag = done.clone();
        let handle = tokio::spawn(async move {
            const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            let mut idx = 0usize;
            while !flag.load(Ordering::Relaxed) {
                let frame = FRAMES[idx % FRAMES.len()];
                print!("\r\x1b[2K  {} {}", cyan(frame), msg);
                let _ = io::stdout().flush();
                idx += 1;
                tokio::time::sleep(Duration::from_millis(85)).await;
            }
            print!("\r\x1b[2K");
            let _ = io::stdout().flush();
        });
        Self {
            done,
            handle: Some(handle),
        }
    }

    pub async fn finish_ok(mut self, message: &str) {
        self.stop_inner().await;
        ok(message);
    }

    pub async fn finish_warn(mut self, message: &str) {
        self.stop_inner().await;
        warn(message);
    }

    pub async fn finish_err(mut self, message: &str) {
        self.stop_inner().await;
        err(message);
    }

    pub async fn clear(mut self) {
        self.stop_inner().await;
    }

    async fn stop_inner(&mut self) {
        self.done.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.await;
        }
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_len_ignores_ansi_escape_codes() {
        let styled = "\x1b[1;36mhello\x1b[0m \x1b[32mworld\x1b[0m";
        assert_eq!(visible_len(styled), 11);
        assert_eq!(visible_len("plain"), 5);
    }

    #[cfg(unix)]
    #[test]
    fn read_key_action_handles_csi_ss3_arrows_and_ignores_unknown_keys() {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let (rfd, wfd) = (fds[0], fds[1]);

        let write_bytes = |data: &[u8]| {
            let n = unsafe { libc::write(wfd, data.as_ptr().cast(), data.len()) };
            assert_eq!(n, data.len() as isize);
        };

        // Standard CSI arrows, SS3 application-mode arrows, modified CSI, Left/Right, unknown key, Enter
        write_bytes(b"\x1b[A\x1b[B\x1bOA\x1bOB\x1b[1;5A\x1b[C\x1b[Dx\r");
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Up);
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Down);
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Up);
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Down);
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Up);
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Ignore);
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Ignore);
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Ignore);
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Confirm);

        // Bare Escape with no follow-up bytes cancels after short poll timeout
        write_bytes(b"\x1b");
        assert_eq!(read_key_action(rfd).unwrap(), KeyAction::Cancel);

        unsafe {
            libc::close(rfd);
            libc::close(wfd);
        }
    }
}
