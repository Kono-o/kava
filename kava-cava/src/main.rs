use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui::Terminal;

use kava_lib::{Backend, Kava};

const TARGET_FPS: u32 = 60;
const FRAME_DUR: Duration = Duration::from_nanos(1_000_000_000 / TARGET_FPS as u64);

const BOTTOM_CHARS: [char; 9] = [
    ' ', '\u{2581}', '\u{2582}', '\u{2583}', '\u{2584}', '\u{2585}', '\u{2586}', '\u{2587}',
    '\u{2588}',
];

// 8 gradient anchor colors (bottom → top)
const GRADIENT_HEX: [&str; 8] = [
    "#E5E5FF", "#D1D1FF", "#BBBBFF", "#A3A3FF",
    "#8782FF", "#7460FF", "#6D42FF", "#7542FF",
];

struct Gradient([Color; 256]);

impl Gradient {
    fn build(height: usize) -> Self {
        let n = height.clamp(2, 256);
        let anchors: Vec<(u8, u8, u8)> = GRADIENT_HEX.iter().map(|h| parse_hex(h)).collect();
        let mut colors = [Color::White; 256];
        for (i, color) in colors.iter_mut().enumerate().take(n) {
            let t = i as f64 / (n - 1) as f64;
            let pos = t * (anchors.len() - 1) as f64;
            let idx = pos as usize;
            let frac = (pos - idx as f64) as f32;
            if idx >= anchors.len() - 1 {
                let (r, g, b) = anchors[anchors.len() - 1];
                *color = Color::Rgb(r, g, b);
            } else {
                let (r0, g0, b0) = anchors[idx];
                let (r1, g1, b1) = anchors[idx + 1];
                *color = Color::Rgb(
                    lerp_u8(r0, r1, frac),
                    lerp_u8(g0, g1, frac),
                    lerp_u8(b0, b1, frac),
                );
            }
        }
        let (r, g, b) = parse_hex(GRADIENT_HEX[7]);
        let last = Color::Rgb(r, g, b);
        for color in &mut colors[n..256] {
            *color = last;
        }
        Gradient(colors)
    }

    fn color_at(&self, row: usize, height: usize) -> Color {
        let n = height.clamp(2, 256);
        let idx = row * (n - 1) / (height - 1).max(1);
        self.0[idx.min(n - 1)]
    }
}

fn parse_hex(hex: &str) -> (u8, u8, u8) {
    let h = hex.trim_start_matches('#');
    let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(0);
    let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(0);
    let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(0);
    (r, g, b)
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round() as u8
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let backend = detect_backend();

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let tbackend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(tbackend)?;
    terminal.clear()?;

    let mut kava =
        Kava::new(backend.clone()).expect("failed to start kava — is the audio system running?");
    kava.set_bars(32);
    let _ = kava.set_cutoffs(50.0, 8000.0);

    let result = run_app(&mut terminal, &mut kava, &backend);

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    if let Err(err) = result {
        eprintln!("Error: {err}");
    }
    Ok(())
}

fn detect_backend() -> Backend {
    #[cfg(feature = "pulse")]
    {
        if let Some(monitor) = detect_pulse_monitor() {
            eprintln!("detected pulseaudio monitor: {monitor}");
            return Backend::Pulse(Some(monitor));
        }
        if detect_pulse() {
            eprintln!("detected pulseaudio (default source)");
            return Backend::Pulse(None);
        }
    }
    #[cfg(feature = "jack")]
    {
        if detect_jack() {
            eprintln!("detected jack");
            return Backend::Jack;
        }
    }
    #[cfg(feature = "alsa")]
    {
        if detect_alsa() {
            eprintln!("detected alsa");
            return Backend::Alsa;
        }
    }
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/kava.fifo".into());
    eprintln!("no audio backend detected, using fifo: {path}");
    Backend::Fifo(PathBuf::from(path))
}

#[cfg(feature = "pulse")]
fn detect_pulse() -> bool {
    if std::env::var("PULSE_SERVER").is_ok() {
        return true;
    }
    if let Ok(uid) = std::env::var("UID") {
        if std::path::Path::new(&format!("/run/user/{uid}/pulse/native")).exists() {
            return true;
        }
    }
    for uid in 1000..1100 {
        if std::path::Path::new(&format!("/run/user/{uid}/pulse/native")).exists() {
            return true;
        }
    }
    false
}

#[cfg(feature = "pulse")]
fn detect_pulse_monitor() -> Option<String> {
    let output = std::process::Command::new("pactl")
        .args(["list", "sources", "short"])
        .output()
        .ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        if line.contains(".monitor") {
            return Some(line.split_whitespace().next()?.to_string());
        }
    }
    None
}

#[cfg(feature = "jack")]
fn detect_jack() -> bool {
    std::process::Command::new("jack_lsp")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(feature = "alsa")]
fn detect_alsa() -> bool {
    std::fs::read_to_string("/proc/asound/cards")
        .map(|s| s.lines().any(|l| l.contains('[')))
        .unwrap_or(false)
}

fn run_app(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    kava: &mut Kava,
    backend: &Backend,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut last_frame = Instant::now();

    loop {
        while event::poll(Duration::ZERO)? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                        KeyCode::Char('c')
                            if key.modifiers.contains(KeyModifiers::CONTROL) =>
                        {
                            return Ok(());
                        }
                        _ => {}
                    }
                }
            }
        }

        let now = Instant::now();
        let elapsed = now.duration_since(last_frame);
        if elapsed < FRAME_DUR {
            let sleep = FRAME_DUR - elapsed;
            let approx = sleep.checked_sub(Duration::from_millis(2)).unwrap_or(Duration::ZERO);
            std::thread::sleep(approx);
            while Instant::now().duration_since(last_frame) < FRAME_DUR {
                std::hint::spin_loop();
            }
        }
        last_frame = Instant::now();

        kava.process_frame();
        let frame = kava.latest_frame();

        terminal.draw(|f| {
            let chunks = Layout::default()
                .constraints([Constraint::Min(1), Constraint::Length(3)])
                .split(f.area());

            render_bars(f, chunks[0], &frame);
            render_status(f, chunks[1], backend, &frame);
        })?;
    }
}

fn resample(bands: &[kava_lib::BandValue], target: usize) -> Vec<f32> {
    if target == 0 || bands.is_empty() {
        return vec![];
    }
    let n = bands.len();
    (0..target)
        .map(|i| {
            let pos = i as f64 * (n - 1) as f64 / (target - 1).max(1) as f64;
            let idx = pos as usize;
            let frac = (pos - idx as f64) as f32;
            if idx + 1 < n {
                bands[idx].value * (1.0 - frac) + bands[idx + 1].value * frac
            } else {
                bands[n - 1].value
            }
        })
        .collect()
}

fn render_bars(f: &mut ratatui::Frame, area: Rect, frame: &kava_lib::Frame) {
    if frame.bands.is_empty() {
        return;
    }

    let height = area.height as usize;
    let width = area.width as usize;
    if height == 0 || width == 0 {
        return;
    }

    let gradient = Gradient::build(height);

    match frame.channels {
        kava_lib::ChannelCount::Stereo => {
            let half_bands = frame.bands.len() / 2;
            let left = &frame.bands[..half_bands];
            let right = &frame.bands[half_bands..];
            render_stereo(f, area, left, right, height, width, &gradient);
        }
        kava_lib::ChannelCount::Mono => {
            render_mono(f, area, &frame.bands, height, width, &gradient);
        }
    }
}

/// How many 2-char bars (with 1-char gaps) fit in `width` columns.
fn bars_that_fit(width: usize) -> usize {
    if width < 2 {
        return 0;
    }
    (width + 1) / 3
}

fn render_mono(
    f: &mut ratatui::Frame,
    area: Rect,
    bands: &[kava_lib::BandValue],
    height: usize,
    width: usize,
    gradient: &Gradient,
) {
    let num_bars = bars_that_fit(width);
    let values = resample(bands, num_bars);

    let mut grid: Vec<Vec<char>> = vec![vec![' '; num_bars]; height];
    for (bar_idx, &val) in values.iter().enumerate() {
        fill_bar_bottom(&mut grid, bar_idx, val, height);
    }

    let lines: Vec<Line> = (0..height)
        .map(|row| {
            let color = gradient.color_at(height - 1 - row, height);
            let mut spans = Vec::new();
            for (i, &ch) in grid[row].iter().enumerate() {
                if i > 0 {
                    spans.push(Span::raw(" "));
                }
                let c = if ch != ' ' { color } else { Color::Reset };
                spans.push(Span::styled(format!("{ch}{ch}"), Style::default().fg(c)));
            }
            Line::from(spans)
        })
        .collect();

    f.render_widget(Paragraph::new(lines), area);
}

fn render_stereo(
    f: &mut ratatui::Frame,
    area: Rect,
    left: &[kava_lib::BandValue],
    right: &[kava_lib::BandValue],
    height: usize,
    width: usize,
    gradient: &Gradient,
) {
    let half_width = (width.saturating_sub(1)) / 2;
    let num_bars = bars_that_fit(half_width);

    let l_values = resample(left, num_bars);
    let r_values = resample(right, num_bars);

    let mut l_grid: Vec<Vec<char>> = vec![vec![' '; num_bars]; height];
    for (i, &val) in l_values.iter().enumerate() {
        fill_bar_bottom(&mut l_grid, i, val, height);
    }

    let mut r_grid: Vec<Vec<char>> = vec![vec![' '; num_bars]; height];
    for (i, &val) in r_values.iter().enumerate() {
        fill_bar_bottom(&mut r_grid, i, val, height);
    }

    let lines: Vec<Line> = (0..height)
        .map(|row| {
            let color = gradient.color_at(height - 1 - row, height);
            let mut spans = Vec::new();

            // Left side (mirrored: iterate bars in reverse so bar 0 is at center)
            for (i, ch) in l_grid[row].iter().enumerate().rev() {
                if i < num_bars - 1 {
                    spans.push(Span::raw(" "));
                }
                let c = if *ch != ' ' { color } else { Color::Reset };
                spans.push(Span::styled(format!("{ch}{ch}"), Style::default().fg(c)));
            }

            // Center gap
            spans.push(Span::raw(" "));

            // Right side (normal order: bar 0 at center)
            for (i, ch) in r_grid[row].iter().enumerate() {
                if i > 0 {
                    spans.push(Span::raw(" "));
                }
                let c = if *ch != ' ' { color } else { Color::Reset };
                spans.push(Span::styled(format!("{ch}{ch}"), Style::default().fg(c)));
            }

            Line::from(spans)
        })
        .collect();

    f.render_widget(Paragraph::new(lines), area);
}

/// Fill a bar from the bottom up using sub-character block elements.
fn fill_bar_bottom(grid: &mut [Vec<char>], bar_idx: usize, value: f32, height: usize) {
    let value = value.clamp(0.0, 1.0);
    let total_sub = height * 8;
    let sub_height = (value * total_sub as f32).round() as usize;
    let full_rows = sub_height / 8;
    let partial = sub_height % 8;

    for (row_idx, grid_row) in grid.iter_mut().enumerate().take(height) {
        let dist_from_bottom = height - 1 - row_idx;
        if dist_from_bottom < full_rows {
            grid_row[bar_idx] = BOTTOM_CHARS[8]; // █
        } else if dist_from_bottom == full_rows && partial > 0 {
            grid_row[bar_idx] = BOTTOM_CHARS[partial];
        }
    }
}

fn render_status(f: &mut ratatui::Frame, area: Rect, backend: &Backend, frame: &kava_lib::Frame) {
    let rms_db = if frame.rms > 0.0 {
        20.0 * frame.rms.log10()
    } else {
        -100.0
    };

    let backend_name = match backend {
        Backend::PipeWire => "pipewire",
        Backend::Pulse(Some(_)) => "pulseaudio:monitor",
        Backend::Pulse(None) => "pulseaudio",
        Backend::Alsa => "alsa",
        Backend::Jack => "jack",
        Backend::Fifo(_) => "fifo",
    };

    let channel = match frame.channels {
        kava_lib::ChannelCount::Stereo => "stereo",
        kava_lib::ChannelCount::Mono => "mono",
    };

    let status = Line::from(vec![
        Span::styled(
            " kava ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!(
            "{backend_name} {channel}  bands:{n}  rms:{rms_db:.1}dB  gain:{gain:.1}x  {state}",
            n = frame.bands.len(),
            gain = frame.autosens_gain,
            state = if frame.silent { "silence" } else { "playing" },
        )),
    ]);

    let help = Line::from(vec![
        Span::styled(" q/Esc/Ctrl+C ", Style::default().fg(Color::DarkGray)),
        Span::raw("quit"),
    ]);

    let block = Block::default()
        .borders(Borders::TOP)
        .border_style(Style::default().fg(Color::DarkGray));

    f.render_widget(Paragraph::new(vec![status, help]).block(block), area);
}
