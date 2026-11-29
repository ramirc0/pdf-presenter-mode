//! `ppm`: a presenter console for PDF slide decks.

mod audience;
mod awake;
mod clock;
mod console;
mod deck;
mod desktop;
mod fonts;
mod identify;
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
mod setup;
mod stage;
mod start_page;
mod talk;
mod timer;
mod watch;
mod xdg;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use clap::Parser;
use gpui::App;

use crate::console::Console;
use crate::deck::Deck;
use crate::launch::{Launch, Projector};
use crate::setup::Setup;
use crate::start_page::{StartPage, StartTalk};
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
    logging::keep_file();
    log::info!(
        "ppm {}, arguments {:?}",
        env!("CARGO_PKG_VERSION"),
        std::env::args().skip(1).collect::<Vec<_>>()
    );
    let first = match cli.deck {
        Some(deck) => {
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
            match launch.open() {
                Ok(deck) => First::Talk(launch, deck),
                // Started from a file manager, ppm has no terminal to show the error in.
                Err(err) => {
                    log::warn!("{err:#}");
                    First::Page(Setup::retry(&launch, format!("{err:#}")))
                }
            }
        }
        None => First::Page(Setup::default()),
    };
    // Set if the talk cannot start. gpui's run returns once the app quits.
    let failed: Rc<RefCell<Option<anyhow::Error>>> = Rc::default();
    // gpui-kit draws its icons from these, such as the lists' carets.
    let application = gpui_platform::application().with_assets(gpui_kit_assets::Assets);
    application.run({
        let failed = failed.clone();
        move |cx| {
            gpui_component::init(cx);
            let started = fonts::install(cx).and_then(|()| {
                look::style_kit(cx);
                match first {
                    First::Talk(launch, deck) => Console::start(launch, deck, cx).map(drop),
                    First::Page(setup) => show_start_page(setup, failed.clone(), cx),
                }
            });
            if let Err(err) = started {
                fail(err, &failed, cx);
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

/// What ppm shows first.
enum First {
    /// The talk, on its opened deck.
    Talk(Launch, Deck),
    /// The start page, with these choices.
    Page(Setup),
}

/// Opens the start page on `setup`. Once the speaker starts the talk there, the talk opens and
/// the page closes. If the talk cannot open, `failed` keeps why and ppm quits.
fn show_start_page(
    setup: Setup,
    failed: Rc<RefCell<Option<anyhow::Error>>>,
    cx: &mut App,
) -> anyhow::Result<()> {
    let (window, page) = StartPage::open(setup, cx)?;
    cx.subscribe(
        &page,
        move |_, StartTalk { launch, deck }: &StartTalk, cx| {
            match Console::start(launch.clone(), deck.clone(), cx) {
                // The talk opened first, so closing the page leaves a window and ppm runs on.
                Ok(_) => {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
                Err(err) => fail(err, &failed, cx),
            }
        },
    )
    .detach();
    Ok(())
}

/// Logs `err`, keeps it in `failed` for `main` to return, and quits.
fn fail(err: anyhow::Error, failed: &RefCell<Option<anyhow::Error>>, cx: &mut App) {
    log::error!("{err:#}");
    *failed.borrow_mut() = Some(err);
    cx.quit();
}
