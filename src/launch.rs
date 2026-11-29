//! What to present and where, from the command line or the start page.

use std::path::PathBuf;

use crate::deck::{self, Deck};
use crate::timer::Countdown;

/// Where the projector window goes.
#[derive(Clone)]
pub enum Projector {
    /// Fullscreen on a monitor: the requested connector, or else the first external one.
    Monitor {
        /// A connector name such as `DP-6`, from `--audience`.
        requested: Option<String>,
    },
    /// A normal window, for rehearsal and screen sharing.
    Windowed,
}

impl Projector {
    /// The connector the audience asks for by name, if any.
    pub fn requested(&self) -> Option<&str> {
        match self {
            Projector::Monitor { requested } => requested.as_deref(),
            Projector::Windowed => None,
        }
    }
}

/// A talk ready to start: the deck, its notes, and where each window goes.
#[derive(Clone)]
pub struct Launch {
    /// The PDF to present.
    pub deck: PathBuf,
    /// A pdfpc file whose notes replace the deck's own.
    pub notes: Option<PathBuf>,
    /// Where the audience window goes.
    pub audience: Projector,
    /// The monitor the presenter goes fullscreen on, or `None` for a normal window.
    pub presenter: Option<String>,
    /// The countdown, against the notes file's.
    pub countdown: Countdown,
}

impl Launch {
    /// Opens the deck and its notes, with the launch's countdown.
    ///
    /// # Errors
    ///
    /// Fails as [`Deck::open`] does.
    pub fn open(&self) -> anyhow::Result<Deck> {
        let mut deck = Deck::open(&self.deck, self.notes.as_deref())?;
        self.countdown.apply(&mut deck.notes.schedule);
        Ok(deck)
    }

    /// The files whose changes reload the deck: the PDF and its notes file.
    pub fn watched(&self) -> Vec<PathBuf> {
        let notes = self.notes.clone();
        vec![
            self.deck.clone(),
            notes.unwrap_or_else(|| deck::sidecar(&self.deck)),
        ]
    }
}
