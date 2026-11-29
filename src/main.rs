//! `ppm`: a presenter console for PDF slide decks.

mod audience;
mod awake;
mod clock;
mod console;
mod deck;
mod desktop;
mod fonts;
mod keys;
mod launch;
mod links;
mod logging;
mod look;
mod monitors;
mod outputs;
mod overview;
mod pdfpc;
mod picture;
mod presenter;
mod render;
mod screen;
mod settings;
#[allow(
    dead_code,
    reason = "the start page, which the gpui-plain and gpui-kit branches each add, calls it"
)]
mod setup;
mod stage;
mod talk;
mod timer;
mod watch;
mod xdg;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use clap::Parser;

use crate::console::Console;
use crate::launch::{Launch, Projector};
use crate::timer::{Countdown, Goal};

/// Present a PDF slide deck.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// The PDF to present. Without it, a start page asks for one.
    deck: Option<PathBuf>,
    /// Read speaker notes from this pdfpc file instead of the PDF's attachment or `<deck>.pdfpc`.
    #[arg(long, value_name = "FILE", requires = "deck")]
    notes: Option<PathBuf>,
    /// Put the audience window on this connector, such as DP-6, instead of the first external monitor.
    #[arg(long, value_name = "CONNECTOR", requires = "deck")]
    audience: Option<String>,
    /// Count down from this many minutes, instead of the notes file's duration.
    #[arg(
        long,
        value_name = "MINUTES",
        conflicts_with = "end_time",
        requires = "deck"
    )]
    duration: Option<u64>,
    /// Count down to this local time, such as 14:30, instead of the notes file's end time.
    #[arg(long, value_name = "HH:MM", requires = "deck")]
    end_time: Option<jiff::civil::Time>,
    /// Put the presenter view fullscreen on this connector, such as eDP-1, instead of a normal window.
    #[arg(long, value_name = "CONNECTOR", requires = "deck")]
    presenter: Option<String>,
    /// Show the audience view as a normal window, for rehearsal and screen sharing.
    #[arg(long, conflicts_with = "audience", requires = "deck")]
    windowed_audience: bool,
    /// List ppm in app launchers and "Open with" menus, by writing a desktop entry that starts
    /// this program to ~/.local/share/applications, and its icon. For installs without a package manager.
    #[arg(long, exclusive = true)]
    install_desktop_entry: bool,
}

fn main() -> anyhow::Result<()> {
    logging::install()?;
    let cli = Cli::parse();
    if cli.install_desktop_entry {
        for path in desktop::install()? {
            println!("Wrote {}", path.display());
        }
        return Ok(());
    }
    if cli.presenter.is_some() && cli.presenter == cli.audience {
        anyhow::bail!("--audience and --presenter name the same monitor");
    }
    let Some(deck) = cli.deck else {
        anyhow::bail!("give the PDF to present: ppm DECK");
    };
    logging::keep_file();
    log::info!(
        "ppm {}, arguments {:?}",
        env!("CARGO_PKG_VERSION"),
        std::env::args().skip(1).collect::<Vec<_>>()
    );
    let countdown = cli
        .end_time
        .map(Goal::EndsAt)
        .or(cli
            .duration
            .map(|minutes| Goal::Length(Duration::from_secs(minutes * 60))))
        .map_or(Countdown::FromNotes, Countdown::Fixed);
    let audience = if cli.windowed_audience {
        Projector::Windowed
    } else {
        Projector::Monitor {
            requested: cli.audience,
        }
    };
    let launch = Launch {
        deck,
        notes: cli.notes,
        audience,
        presenter: cli.presenter,
        countdown,
    };
    let deck = launch.open()?;
    // Set if the talk cannot start. gpui's run returns once the app quits.
    let failed: Rc<RefCell<Option<anyhow::Error>>> = Rc::default();
    gpui_platform::application().run({
        let failed = failed.clone();
        move |cx| {
            let started = fonts::install(cx).and_then(|()| Console::start(launch, deck, cx));
            if let Err(err) = started {
                log::error!("{err:#}");
                *failed.borrow_mut() = Some(err);
                cx.quit();
            }
        }
    });
    if let Some(err) = failed.take() {
        return Err(err.context(
            "ppm could not start. A Nix build outside NixOS needs nixGL for its GPU driver: \
             `nixVulkanIntel ppm DECK`",
        ));
    }
    Ok(())
}
