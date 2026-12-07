mod view;

use std::{
    env,
    error::Error,
    fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
};

use chrono::{Days, NaiveDate};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{DefaultTerminal, Frame};
use tripbinder::journey::Trip;
use tripbinder_pdf::{export_trip_pdf_file, PdfOptions, Scope};

const HELP: &str = "Usage: tripbinder-tui <trip.json>\n       tripbinder-tui --demo";
const DEMO: &str = include_str!("../demo.json");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Itinerary,
    Bookings,
    Budget,
    Checks,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Itinerary, Self::Bookings, Self::Budget, Self::Checks];

    fn title(self) -> &'static str {
        match self {
            Self::Itinerary => "Itinerary",
            Self::Bookings => "Bookings",
            Self::Budget => "Budget",
            Self::Checks => "Checks",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

struct App {
    trip: Trip,
    path: Option<PathBuf>,
    day: NaiveDate,
    tab: Tab,
    scroll: u16,
    max_scroll: u16,
    page: u16,
    status: String,
}

impl App {
    fn new(trip: Trip, path: Option<PathBuf>) -> Self {
        Self {
            day: trip.start,
            trip,
            path,
            tab: Tab::default(),
            scroll: 0,
            max_scroll: 0,
            page: 1,
            status: String::new(),
        }
    }

    fn show_tab(&mut self, index: usize) {
        let tab = Tab::ALL[index % Tab::ALL.len()];
        if tab != self.tab {
            self.tab = tab;
            self.scroll = 0;
        }
    }

    fn shift_day(&mut self, forward: bool) {
        let next = if forward {
            self.day.checked_add_days(Days::new(1))
        } else {
            self.day.checked_sub_days(Days::new(1))
        };
        if let Some(next) = next.filter(|day| *day >= self.trip.start && *day <= self.trip.end) {
            self.day = next;
            self.scroll = 0;
        }
    }

    fn reload(&mut self) {
        let Some(path) = &self.path else { return };
        match read_trip(path) {
            Ok(trip) => {
                self.day = self.day.min(trip.end).max(trip.start);
                self.trip = trip;
                self.status = "Reloaded from disk".into();
            }
            Err(error) => self.status = format!("Reload failed: {error}"),
        }
    }

    fn export_pdf(&mut self, scope: Scope) {
        let Some(path) = &self.path else {
            self.status = "Open a trip file to export a PDF".into();
            return;
        };
        let output = match scope {
            Scope::FullTrip => path.with_extension("pdf"),
            Scope::Checklist => {
                let mut name = path.file_stem().unwrap_or_default().to_owned();
                name.push("-checklist.pdf");
                path.with_file_name(name)
            }
        };
        let options = PdfOptions {
            scope,
            ..PdfOptions::default()
        };
        self.status = match export_trip_pdf_file(&self.trip, &options, &output) {
            Ok(()) => format!("Exported {}", output.display()),
            Err(error) => format!("PDF export failed: {error}"),
        };
    }

    /// Returns false when the user asks to exit.
    fn handle_key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return true;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return false,
            KeyCode::Char(digit @ '1'..='4') => self.show_tab((digit as u8 - b'1') as usize),
            KeyCode::Tab => self.show_tab(self.tab.index() + 1),
            KeyCode::BackTab => self.show_tab(self.tab.index() + Tab::ALL.len() - 1),
            KeyCode::Left | KeyCode::Char('h') if self.tab == Tab::Itinerary => {
                self.shift_day(false)
            }
            KeyCode::Right | KeyCode::Char('l') if self.tab == Tab::Itinerary => {
                self.shift_day(true)
            }
            KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll = self.scroll.saturating_add(1).min(self.max_scroll)
            }
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(self.page),
            KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(self.page).min(self.max_scroll)
            }
            KeyCode::Home => self.scroll = 0,
            KeyCode::End => self.scroll = self.max_scroll,
            KeyCode::Char('r') => self.reload(),
            KeyCode::Char('p') => self.export_pdf(Scope::FullTrip),
            KeyCode::Char('P') => self.export_pdf(Scope::Checklist),
            _ => {}
        }
        true
    }

    fn draw(&mut self, frame: &mut Frame) {
        view::draw(self, frame);
    }
}

fn read_trip(path: &Path) -> Result<Trip, Box<dyn Error>> {
    Ok(Trip::from_json(&fs::read_to_string(path)?)?)
}

fn run(terminal: &mut DefaultTerminal, mut app: App) -> io::Result<()> {
    loop {
        terminal.draw(|frame| app.draw(frame))?;
        if let Event::Key(key) = event::read()? {
            if !app.handle_key(key) {
                return Ok(());
            }
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let arg = args.next();
    if args.next().is_some() {
        return Err(HELP.into());
    }
    let (trip, path) = match arg {
        None => {
            println!("{HELP}");
            return Ok(());
        }
        Some(arg) if arg == "--help" || arg == "-h" => {
            println!("{HELP}");
            return Ok(());
        }
        Some(arg) if arg == "--demo" => (Trip::from_json(DEMO)?, None),
        Some(arg) => {
            let path = PathBuf::from(arg);
            let trip = read_trip(&path)
                .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
            (trip, Some(path))
        }
    };
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("TripBinder TUI requires an interactive terminal".into());
    }
    let mut terminal = ratatui::try_init()?;
    let result = run(&mut terminal, App::new(trip, path));
    let restored = ratatui::try_restore();
    result?;
    restored?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    #[test]
    fn demo_navigation_renders_each_view() {
        let mut app = App::new(Trip::from_json(DEMO).unwrap(), None);
        let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
        let mut draw = |app: &mut App| {
            terminal.draw(|frame| app.draw(frame)).unwrap();
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        let first = draw(&mut app);
        assert!(first.contains("Tokyo Station"));
        assert!(first.replace(' ', "").contains("清水寺"));
        app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert!(draw(&mut app).contains("Lunch in Nishiki Market"));
        app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
        assert!(draw(&mut app).contains("To book"));
        app.handle_key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE));
        assert!(draw(&mut app).contains("40500"));
        app.handle_key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE));
        assert!(draw(&mut app).contains("1 warning"));
        assert!(!app.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)));
    }
}
