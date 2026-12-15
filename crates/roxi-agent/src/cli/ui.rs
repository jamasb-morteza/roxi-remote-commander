//! Terminal UI primitives for the interactive `roxicommander` CLI.
//! Zero external TUI crates: pure ANSI + rounded Unicode boxes + raw-mode arrow navigation.
use std::{
    io::{self, BufRead, Read, Write},
    os::unix::io::AsRawFd,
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
    unsafe { libc::isatty(io::stdin().as_raw_fd()) == 1 }
}

pub fn is_stdout_tty() -> bool {
    unsafe { libc::isatty(io::stdout().as_raw_fd()) == 1 }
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
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::ioctl(io::stdout().as_raw_fd(), libc::TIOCGWINSZ, &mut ws) };
    if rc == 0 && ws.ws_col >= 48 {
        (ws.ws_col as usize).min(96)
    } else {
        72
    }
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

struct RawTermGuard {
    fd: i32,
    original: libc::termios,
}

impl RawTermGuard {
    fn enable() -> Option<Self> {
        let fd = io::stdin().as_raw_fd();
        let mut original: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut original) } != 0 {
            return None;
        }
        let mut raw = original;
        raw.c_lflag &= !(libc::ICANON | libc::ECHO);
        raw.c_cc[libc::VMIN] = 1;
        raw.c_cc[libc::VTIME] = 0;
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
            return None;
        }
        Some(Self { fd, original })
    }
}

impl Drop for RawTermGuard {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.original);
        }
    }
}

/// Interactive arrow-key selector (`↑`/`↓` + `Enter`, `j`/`k`, `1..9`, `Esc`/`q` to cancel).
/// Falls back cleanly to a numbered prompt when stdin/stdout is not a TTY.
pub fn select(title: &str, items: &[(&str, &str)], default_idx: usize) -> io::Result<Option<usize>> {
    if items.is_empty() {
        return Ok(None);
    }
    let default_idx = default_idx.min(items.len() - 1);

    if !is_stdin_tty() || !is_stdout_tty() {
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

    let mut selected = default_idx;
    let Some(_guard) = RawTermGuard::enable() else {
        return Ok(Some(default_idx));
    };

    let mut stdout = io::stdout();
    let _ = write!(stdout, "\x1b[?25l");
    println!(
        "  {} {}",
        bold(title),
        dim("(↑/↓ to move, Enter to select, Esc to cancel)")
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

    let mut stdin = io::stdin();
    let mut byte = [0u8; 1];
    let result = loop {
        if stdin.read(&mut byte)? == 0 {
            break None;
        }
        match byte[0] {
            b'\r' | b'\n' => break Some(selected),
            b'q' | 3 => break None, // q or Ctrl+C
            b'k' => {
                selected = if selected == 0 { items.len() - 1 } else { selected - 1 };
                render(&mut stdout, selected, false)?;
            }
            b'j' => {
                selected = (selected + 1) % items.len();
                render(&mut stdout, selected, false)?;
            }
            b'1'..=b'9' => {
                let idx = (byte[0] - b'1') as usize;
                if idx < items.len() {
                    selected = idx;
                    render(&mut stdout, selected, false)?;
                    break Some(selected);
                }
            }
            0x1b => {
                // Check with a short poll whether an arrow-key escape sequence follows or bare Esc was pressed.
                let mut pfd = libc::pollfd {
                    fd: io::stdin().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                let ready = unsafe { libc::poll(&mut pfd, 1, 50) };
                if ready <= 0 {
                    break None;
                }
                let mut seq = [0u8; 2];
                if stdin.read(&mut seq[0..1]).unwrap_or(0) == 1 && seq[0] == b'[' {
                    if stdin.read(&mut seq[1..2]).unwrap_or(0) == 1 {
                        match seq[1] {
                            b'A' => {
                                selected = if selected == 0 { items.len() - 1 } else { selected - 1 };
                                render(&mut stdout, selected, false)?;
                            }
                            b'B' => {
                                selected = (selected + 1) % items.len();
                                render(&mut stdout, selected, false)?;
                            }
                            _ => {}
                        }
                    }
                } else {
                    break None;
                }
            }
            _ => {}
        }
    };

    let _ = write!(stdout, "\x1b[?25h");
    let _ = stdout.flush();
    Ok(result)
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
}
