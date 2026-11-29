//! The start page's choices, apart from how the page draws them: the deck, where the two
//! windows go, and the countdown.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::deck::Deck;
use crate::launch::{Launch, Projector};
use crate::monitors::audience_monitor;
use crate::timer::{Countdown, Goal};
use crate::xdg::tilde_home;

/// Where the start page sends a window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Spot {
    /// The audience takes the first external monitor and follows hotplug.
    /// The presenter goes fullscreen on the monitor the start page is on.
    #[default]
    Auto,
    /// Fullscreen on this monitor.
    Monitor(String),
    /// A normal window.
    Window,
}

impl Spot {
    /// How the audience choice reads, among the monitors `names`, with the presenter on `presenter`.
    pub fn audience_label(&self, names: &[String], presenter: Option<&str>) -> String {
        match self {
            Spot::Auto => match audience_monitor(names, None, presenter) {
                Some(index) => format!("Auto: first external, now {}", names[index]),
                None => String::from("Auto: first external, none yet"),
            },
            Spot::Monitor(monitor) => monitor.clone(),
            Spot::Window => String::from("A window"),
        }
    }

    /// How the presenter choice reads, with the start page on the monitor `here`.
    pub fn presenter_label(&self, here: Option<&str>) -> String {
        match (self, here) {
            (Spot::Auto, Some(monitor)) => format!("Fullscreen on this screen, {monitor}"),
            (Spot::Auto, None) => String::from("Fullscreen on this screen"),
            (Spot::Monitor(monitor), _) => format!("Fullscreen on {monitor}"),
            (Spot::Window, _) => String::from("A window"),
        }
    }
}

/// The start page's choices.
#[derive(Default)]
pub struct Setup {
    /// The deck's path, as typed.
    path: String,
    /// The deck opened from `path`, or why it did not open. `None` until a path is entered.
    opened: Option<Result<Deck, String>>,
    audience: Spot,
    presenter: Spot,
    /// The countdown in minutes, as typed.
    minutes: String,
    /// The end time, as typed, such as `14:30`.
    ends_at: String,
    /// Whether the speaker or the command line set the timer fields. Until then, each deck
    /// opened fills them from its notes.
    timer_typed: bool,
    /// A pdfpc file whose notes replace the deck's own, from `--notes`.
    notes: Option<PathBuf>,
}

impl Setup {
    /// The page for a talk from the command line, `launch`, whose deck did not open, saying `why`.
    /// It keeps the command line's choices.
    pub fn retry(launch: &Launch, why: String) -> Self {
        let audience = match &launch.audience {
            Projector::Monitor { requested: None } => Spot::Auto,
            Projector::Monitor {
                requested: Some(monitor),
            } => Spot::Monitor(monitor.clone()),
            Projector::Windowed => Spot::Window,
        };
        let fixed = match launch.countdown {
            Countdown::Fixed(goal) => Some(goal),
            Countdown::FromNotes | Countdown::Off => None,
        };
        let (minutes, ends_at) = timer_fields(fixed);
        Self {
            path: tilde_home(&launch.deck),
            opened: Some(Err(why)),
            audience,
            // Without --presenter, the presenter is a normal window.
            presenter: launch.presenter.clone().map_or(Spot::Window, Spot::Monitor),
            minutes,
            ends_at,
            timer_typed: fixed.is_some(),
            notes: launch.notes.clone(),
        }
    }

    /// The deck's path, as typed.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The deck opened from the typed path, or why it did not open, once a path was entered.
    pub fn opened(&self) -> Option<Result<&Deck, &str>> {
        self.opened
            .as_ref()
            .map(|opened| opened.as_ref().map_err(String::as_str))
    }

    /// The countdown in minutes, as typed.
    pub fn minutes(&self) -> &str {
        &self.minutes
    }

    /// The end time, as typed.
    pub fn ends_at(&self) -> &str {
        &self.ends_at
    }

    /// Where the audience goes.
    pub fn audience(&self) -> &Spot {
        &self.audience
    }

    /// Where the presenter goes.
    pub fn presenter(&self) -> &Spot {
        &self.presenter
    }

    /// Takes `path` as the deck's path, typed. The deck it names is not open yet.
    pub fn type_path(&mut self, path: String) {
        self.path = path;
        self.opened = None;
    }

    /// Takes `minutes` as the countdown's length, typed. From now on the timer fields keep
    /// what the speaker typed.
    pub fn type_minutes(&mut self, minutes: String) {
        self.minutes = minutes;
        self.timer_typed = true;
    }

    /// Takes `ends_at` as the countdown's end time, typed, such as `14:30`.
    pub fn type_end_time(&mut self, ends_at: String) {
        self.ends_at = ends_at;
        self.timer_typed = true;
    }

    /// Opens the deck at `path`, picked from a list or the file chooser.
    pub fn choose_deck(&mut self, path: &Path) {
        self.path = path.display().to_string();
        self.open();
    }

    /// The folder of the typed path, if it exists, where the file chooser starts.
    pub fn folder(&self) -> Option<PathBuf> {
        expand_home(self.path.trim())
            .parent()
            .filter(|folder| folder.is_dir())
            .map(Path::to_path_buf)
    }

    /// Opens the deck at the typed path, unless it is open. A deck that did not open is tried
    /// again, since its file may be fixed by now.
    pub fn open_typed(&mut self) {
        let unopened = !matches!(self.opened, Some(Ok(_)));
        if unopened && !self.path.trim().is_empty() {
            self.open();
        }
    }

    /// Opens the deck at the typed path, and fills the timer from its notes.
    fn open(&mut self) {
        let opened = Deck::open(&expand_home(self.path.trim()), self.notes.as_deref());
        if let Ok(deck) = &opened
            && !self.timer_typed
        {
            (self.minutes, self.ends_at) = timer_fields(deck.notes.schedule.goal);
        }
        self.opened = Some(opened.map_err(|err| format!("{err:#}")));
    }

    /// Sends the audience to `spot`, among the monitors `names`, with the page on `here`.
    /// A presenter on that monitor moves to where the audience was.
    pub fn choose_audience(&mut self, spot: Spot, names: &[String], here: Option<&str>) {
        let Spot::Monitor(monitor) = &spot else {
            self.audience = spot;
            return;
        };
        let presenter = self.presenter_on(here);
        if presenter.as_ref() == Some(monitor) {
            let audience = self.audience_on(names, presenter.as_deref());
            self.presenter = audience.map_or(Spot::Window, Spot::Monitor);
        }
        self.audience = spot;
    }

    /// Sends the presenter to `spot`, among the monitors `names`, with the page on `here`.
    /// An audience on that monitor moves to where the presenter was.
    pub fn choose_presenter(&mut self, spot: Spot, names: &[String], here: Option<&str>) {
        let Spot::Monitor(monitor) = &spot else {
            self.presenter = spot;
            return;
        };
        let presenter = self.presenter_on(here);
        if self.audience_on(names, presenter.as_deref()).as_ref() == Some(monitor) {
            self.audience = presenter.map_or(Spot::Auto, Spot::Monitor);
        }
        self.presenter = spot;
    }

    /// The monitor the presenter goes fullscreen on, with the start page on `here`.
    pub fn presenter_on(&self, here: Option<&str>) -> Option<String> {
        match &self.presenter {
            Spot::Auto => here.map(Into::into),
            Spot::Monitor(monitor) => Some(monitor.clone()),
            Spot::Window => None,
        }
    }

    /// The monitor the audience goes to among `names`, with the presenter on `presenter`.
    pub fn audience_on(&self, names: &[String], presenter: Option<&str>) -> Option<String> {
        let requested = match &self.audience {
            Spot::Auto => None,
            Spot::Monitor(monitor) => Some(monitor.as_str()),
            Spot::Window => return None,
        };
        audience_monitor(names, requested, presenter).map(|index| names[index].clone())
    }

    /// The countdown typed into the timer fields.
    ///
    /// # Errors
    ///
    /// Fails with the reason to show if the fields hold no countdown ppm can run.
    pub fn goal(&self) -> Result<Option<Goal>, &'static str> {
        match (self.minutes.trim(), self.ends_at.trim()) {
            ("", "") => Ok(None),
            (minutes, "") => minutes
                .parse::<u64>()
                .ok()
                .filter(|&minutes| minutes > 0)
                .map(|minutes| Some(Goal::Length(Duration::from_secs(minutes * 60))))
                .ok_or("minutes must be a whole number"),
            ("", time) => time
                .parse()
                .map(|time| Some(Goal::EndsAt(time)))
                .map_err(|_| "the end time must look like 14:30"),
            _ => Err("set minutes or an end time, not both"),
        }
    }

    /// Whether the talk can start: the deck is open and the timer fields make sense.
    pub fn ready(&self) -> bool {
        matches!(self.opened, Some(Ok(_))) && self.goal().is_ok()
    }

    /// The talk the choices describe, with the page on `here`, once a deck is open.
    /// It opens the deck again, so the talk and its reload watch start from the files as they
    /// are now. If that fails, the page shows why.
    pub fn launch(&mut self, here: Option<&str>) -> Option<(Launch, Deck)> {
        let typed = self.goal().ok()?;
        let Some(Ok(checked)) = &self.opened else {
            return None;
        };
        // Fields that still show the notes file's countdown follow the notes file, on reloads too.
        let countdown = match typed {
            _ if typed == checked.notes.schedule.goal => Countdown::FromNotes,
            Some(goal) => Countdown::Fixed(goal),
            None => Countdown::Off,
        };
        let audience = match &self.audience {
            Spot::Auto => Projector::Monitor { requested: None },
            Spot::Monitor(monitor) => Projector::Monitor {
                requested: Some(monitor.clone()),
            },
            Spot::Window => Projector::Windowed,
        };
        let launch = Launch {
            deck: expand_home(self.path.trim()),
            notes: self.notes.clone(),
            audience,
            presenter: self.presenter_on(here),
            countdown,
        };
        match launch.open() {
            Ok(deck) => Some((launch, deck)),
            Err(err) => {
                self.opened = Some(Err(format!("{err:#}")));
                None
            }
        }
    }
}

/// The minutes and end time fields that show `goal`.
fn timer_fields(goal: Option<Goal>) -> (String, String) {
    match goal {
        Some(Goal::Length(length)) => ((length.as_secs() / 60).to_string(), String::new()),
        Some(Goal::EndsAt(time)) => (String::new(), time.strftime("%H:%M").to_string()),
        None => (String::new(), String::new()),
    }
}

/// The choices for a window: the default, each monitor in `names` but `except`, and a window.
pub fn spots(names: &[String], except: Option<&str>) -> Vec<Spot> {
    let monitors = names
        .iter()
        .filter(|name| !name.is_empty() && Some(name.as_str()) != except)
        .map(|name| Spot::Monitor(name.clone()));
    std::iter::once(Spot::Auto)
        .chain(monitors)
        .chain([Spot::Window])
        .collect()
}

/// `path` with a leading `~/` replaced by the home directory.
fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        format!("{}/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
    }

    fn opened(path: &str) -> Setup {
        let mut setup = Setup {
            path: path.into(),
            ..Default::default()
        };
        setup.open();
        setup
    }

    /// A copy of the fixture deck in its own folder, with a sidecar that counts down 20 minutes.
    fn deck_with_countdown(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ppm-setup-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(fixture("basic.pdf"), dir.join("talk.pdf")).unwrap();
        let notes = r#"{"pdfpcFormat": 2, "duration": 20, "pages": []}"#;
        std::fs::write(dir.join("talk.pdfpc"), notes).unwrap();
        dir.join("talk.pdf")
    }

    const TWENTY_MINUTES: Option<Goal> = Some(Goal::Length(Duration::from_secs(20 * 60)));

    #[test]
    fn clearing_the_timer_turns_the_countdown_off() {
        let deck = deck_with_countdown("cleared");
        let mut setup = opened(deck.to_str().unwrap());
        assert_eq!(setup.minutes, "20");
        setup.type_minutes(String::new());
        let (launch, opened) = setup.launch(Some("eDP-1")).unwrap();
        assert_eq!(opened.notes.schedule.goal, None);
        // A reload opens the deck the way the launch says, and must not bring the countdown back.
        assert_eq!(launch.open().unwrap().notes.schedule.goal, None);
        std::fs::remove_dir_all(deck.parent().unwrap()).unwrap();
    }

    #[test]
    fn untouched_timer_fields_follow_the_notes_file() {
        let deck = deck_with_countdown("untouched");
        let mut setup = opened(deck.to_str().unwrap());
        let (launch, opened) = setup.launch(Some("eDP-1")).unwrap();
        assert_eq!(opened.notes.schedule.goal, TWENTY_MINUTES);
        assert_eq!(launch.open().unwrap().notes.schedule.goal, TWENTY_MINUTES);
        std::fs::remove_dir_all(deck.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_typed_countdown_overrides_the_notes_file() {
        let deck = deck_with_countdown("typed");
        let mut setup = opened(deck.to_str().unwrap());
        setup.type_minutes("30".into());
        let (launch, opened) = setup.launch(Some("eDP-1")).unwrap();
        let thirty = Some(Goal::Length(Duration::from_secs(30 * 60)));
        assert_eq!(opened.notes.schedule.goal, thirty);
        assert_eq!(launch.open().unwrap().notes.schedule.goal, thirty);
        std::fs::remove_dir_all(deck.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_defaults_send_the_audience_out_and_keep_the_presenter_here() {
        let mut setup = opened(&fixture("basic.pdf"));
        let (launch, deck) = setup.launch(Some("eDP-1")).unwrap();
        assert!(matches!(
            launch.audience,
            Projector::Monitor { requested: None }
        ));
        assert_eq!(launch.presenter.as_deref(), Some("eDP-1"));
        assert_eq!(launch.deck, PathBuf::from(fixture("basic.pdf")));
        assert!(!deck.pages.is_empty());
    }

    #[test]
    fn a_window_choice_becomes_a_window() {
        let mut setup = opened(&fixture("basic.pdf"));
        setup.choose_audience(Spot::Window, &[], None);
        setup.choose_presenter(Spot::Window, &[], None);
        let (launch, _) = setup.launch(Some("eDP-1")).unwrap();
        assert!(matches!(launch.audience, Projector::Windowed));
        assert_eq!(launch.presenter, None);
    }

    #[test]
    fn a_bad_deck_says_why_and_cannot_start() {
        let mut setup = opened(&fixture("truncated.pdf"));
        assert!(matches!(setup.opened(), Some(Err(why)) if why.contains("%%EOF")));
        assert!(setup.launch(None).is_none());
    }

    #[test]
    fn start_reads_the_files_as_they_are_now() {
        let deck = deck_with_countdown("restart");
        let mut setup = opened(deck.to_str().unwrap());
        // The speaker fixes the notes after the page checked the deck.
        let notes = r#"{"pdfpcFormat": 2, "pages": [{"idx": 0, "note": "Fixed."}]}"#;
        std::fs::write(deck.with_extension("pdfpc"), notes).unwrap();
        let (launch, opened) = setup.launch(Some("eDP-1")).unwrap();
        assert_eq!(opened.notes.on_page(0), Some("Fixed."));
        // The untouched fields showed the old notes' countdown, so the talk follows the notes file.
        assert_eq!(launch.countdown, Countdown::FromNotes);
        assert_eq!(opened.notes.schedule.goal, None);
        std::fs::remove_dir_all(deck.parent().unwrap()).unwrap();
    }

    #[test]
    fn retry_keeps_the_command_line_choices_also_after_a_reopen() {
        let deck = deck_with_countdown("retry");
        let notes = deck.with_extension("pdfpc");
        let launch = Launch {
            deck: deck.clone(),
            notes: Some(notes.clone()),
            audience: Projector::Monitor {
                requested: Some("DP-6".into()),
            },
            presenter: None,
            countdown: Countdown::Fixed(Goal::Length(Duration::from_secs(25 * 60))),
        };
        let mut setup = Setup::retry(&launch, "it was half written".into());
        assert!(matches!(setup.opened(), Some(Err("it was half written"))));
        assert_eq!(setup.audience, Spot::Monitor("DP-6".into()));
        assert_eq!(setup.presenter, Spot::Window);
        assert_eq!(setup.minutes, "25");
        // The deck opens now, and its notes say 20 minutes. The command line said 25.
        setup.open_typed();
        assert_eq!(setup.minutes, "25");
        let (launch, opened) = setup.launch(Some("eDP-1")).unwrap();
        assert_eq!(launch.notes, Some(notes));
        assert_eq!(launch.presenter, None);
        let twenty_five = Some(Goal::Length(Duration::from_secs(25 * 60)));
        assert_eq!(opened.notes.schedule.goal, twenty_five);
        std::fs::remove_dir_all(deck.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_timer_reads_minutes_or_an_end_time() {
        let mut setup = Setup::default();
        assert_eq!(setup.goal(), Ok(None));
        setup.type_minutes("20".into());
        assert_eq!(
            setup.goal(),
            Ok(Some(Goal::Length(Duration::from_secs(20 * 60))))
        );
        setup.type_end_time("14:30".into());
        assert!(setup.goal().is_err());
        setup.type_minutes(String::new());
        assert_eq!(
            setup.goal(),
            Ok(Some(Goal::EndsAt(jiff::civil::time(14, 30, 0, 0))))
        );
        setup.type_end_time("soon".into());
        assert!(setup.goal().is_err());
    }

    /// A laptop panel with an external monitor beside it.
    fn desk() -> Vec<String> {
        vec!["eDP-1".into(), "DP-6".into()]
    }

    #[test]
    fn sending_the_audience_to_the_presenter_swaps_them() {
        let mut setup = Setup::default();
        setup.choose_audience(Spot::Monitor("eDP-1".into()), &desk(), Some("eDP-1"));
        assert_eq!(setup.audience, Spot::Monitor("eDP-1".into()));
        assert_eq!(setup.presenter, Spot::Monitor("DP-6".into()));
    }

    #[test]
    fn the_presenter_takes_the_audience_monitor_by_swapping() {
        let mut setup = Setup::default();
        setup.choose_presenter(Spot::Monitor("DP-6".into()), &desk(), Some("eDP-1"));
        assert_eq!(setup.presenter, Spot::Monitor("DP-6".into()));
        assert_eq!(setup.audience, Spot::Monitor("eDP-1".into()));
    }

    #[test]
    fn labels_name_the_monitor_each_choice_means_now() {
        let names = desk();
        assert_eq!(
            Spot::Auto.audience_label(&names, Some("eDP-1")),
            "Auto: first external, now DP-6"
        );
        assert_eq!(
            Spot::Auto.audience_label(&names[..1], None),
            "Auto: first external, none yet"
        );
        assert_eq!(
            Spot::Auto.presenter_label(Some("eDP-1")),
            "Fullscreen on this screen, eDP-1"
        );
        assert_eq!(
            Spot::Monitor("DP-6".into()).presenter_label(None),
            "Fullscreen on DP-6"
        );
    }

    #[test]
    fn a_home_path_expands() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(
            expand_home("~/talk.pdf"),
            PathBuf::from(home).join("talk.pdf")
        );
        assert_eq!(expand_home("/tmp/talk.pdf"), PathBuf::from("/tmp/talk.pdf"));
    }
}
