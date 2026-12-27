//! New versions of Mailroom itself. `olo-app-update`, which the owner's other
//! apps for Olo have too, looks for them, tries them and puts them in place;
//! its SPEC.md says what a person sees. Here is what is Mailroom's own: who
//! it is, what its engine needs of the computer, and the words.

use std::{
    process::ExitCode,
    sync::{Mutex, OnceLock, PoisonError},
};

use mailroom_engine::clock;
pub use olo_app_update::{Answer, Fault, Offer, Prepared, Release, Stop, Updates, restart, restarts};
use olo_app_update::{App, Step};

use crate::{
    APP_ID,
    lacks::{self, Lacks},
    words::w,
};

fn app() -> App {
    // (A build for tests can say that it is a release. A release can't say
    // that it is another.)
    let pretends = if cfg!(debug_assertions) { std::env::var("MAILROOM_VERSION").ok() } else { None };
    App {
        name: "Mailroom",
        repo: "florisvlasveld/olo-mailroom",
        program: "mailroom",
        id: APP_ID,
        release: Some(format!("v{}", pretends.unwrap_or_else(crate::version))),
        state: olo_xdg::state_dir().with_file_name("mailroom"),
        // (57 MB in December 2026, with the engine. 216 when it is unpacked.)
        largest: 128 << 20,
        unpacked: 512 << 20,
        standin: "MAILROOM_UPDATES_FROM",
        clock: clock::seconds,
    }
}

/// None: this one was built from source, and never looks. Asked for once at
/// the start, while the program still has its name.
pub fn updates() -> Option<&'static Updates> {
    static ALL: OnceLock<Option<Updates>> = OnceLock::new();
    ALL.get_or_init(|| Updates::of(app())).as_ref()
}

/// `mailroom --check-update` and `--update`.
pub fn command(args: &[String]) -> Option<ExitCode> {
    let done = olo_app_update::command(app(), args, || None)?;
    if args[0] == "--update"
        && done == ExitCode::SUCCESS
        && let Some(l) = updates().and_then(Updates::prefix).and_then(|p| lacks::of(&p.join("lib/mailroom")))
    {
        eprintln!("mailroom: {l}");
    }
    Some(done)
}

/// What the line at the foot tells of, beside what there is.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Doing {
    #[default]
    Nothing,
    Asks,
    /// So many percent of it are here.
    Gets(Release, u8),
    Installs(Release),
    /// It is ready, and the person is told what the computer lacks.
    Waits(Release),
    /// It is there, and this one can't go on as it by itself.
    Installed(Release),
    Failed(Release, String),
}

/// What a window hears of it.
pub enum Told {
    /// And whether this Mailroom can be replaced by a new one.
    Offer(Option<Offer>, bool),
    Doing(Doing),
    /// The person asked, and this is the answer.
    Answer(Result<Answer, Fault>),
    Ready(Prepared, Lacks),
    Placed(Release),
}

/// Writes down what the person said, and tells what there is then. One at a
/// time, and read in its turn: a look that began before someone said Later
/// would bring the line back.
pub fn offer(u: &Updates, said: impl FnOnce(), tell: &dyn Fn(Told)) {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    said();
    tell(Told::Offer(u.offer(), u.prefix().is_some()));
}

/// Gets it ready, and puts it in place unless the computer lacks something
/// that its engine needs. For a thread of its own.
pub fn install(u: &Updates, r: Release, stop: &Stop, tell: &dyn Fn(Told)) {
    let ready = u.prepare(r, stop, &mut |s| {
        tell(Told::Doing(match s {
            Step::Getting(part) => Doing::Gets(r, part),
            Step::Installing => Doing::Installs(r),
        }));
    });
    match ready {
        Ok(p) => match lacks::of(&p.folder().join("lib/mailroom")) {
            None => tell(place(p)),
            Some(l) => tell(Told::Ready(p, l)),
        },
        Err(e) => tell(failed(r, &e)),
    }
}

pub fn place(p: Prepared) -> Told {
    let r = p.release();
    p.place().map_or_else(|e| failed(r, &e), |()| Told::Placed(r))
}

fn failed(r: Release, e: &Fault) -> Told {
    Told::Doing(why(e).map_or(Doing::Nothing, |why| Doing::Failed(r, why)))
}

/// None: the person stopped it. The detail is in the log.
pub fn why(e: &Fault) -> Option<String> {
    Some(match e {
        Fault::Network(_) => w("GitHub couldn’t be reached").into(),
        Fault::Damaged(_) => w("the download was damaged").into(),
        Fault::Contents(_) => w("the archive doesn’t hold what it should").into(),
        Fault::WontStart(_) => w("the new version didn’t start on this computer").into(),
        Fault::DiskFull(_) => w("the disk is full").into(),
        Fault::CantWrite(folder, _) => say!("it couldn’t write to {}", folder),
        Fault::Stopped => return None,
    })
}
